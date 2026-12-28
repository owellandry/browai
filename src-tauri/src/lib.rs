mod mcp;

use cookie::Cookie;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::webview::{DownloadEvent, PageLoadEvent, WebviewBuilder};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, Webview, WebviewUrl, WindowEvent};
use url::Url;

const TOOLBAR_HEIGHT: f64 = 88.0;
const PROFILE_ID: [u8; 16] = *b"browai-profile01";
const PAGE_INSTRUMENTATION: &str = r#"
(() => {
  if (window.__browaiInstalled) return;
  window.__browaiInstalled = true;
  window.__browaiExtraHeaders = window.__browaiPendingExtraHeaders || {};
  delete window.__browaiPendingExtraHeaders;
  window.__browaiLogs = { network: [], ws: [], responses: {} };
  const log = window.__browaiLogs;
  const cap = (items, value, max = 1000) => { items.push(value); if (items.length > max) items.splice(0, items.length - max); };
  const requestId = () => `${Date.now()}-${Math.random().toString(16).slice(2)}`;
  const nativeFetch = window.fetch.bind(window);
  window.fetch = async (input, init = {}) => {
    const id = requestId();
    const url = typeof input === 'string' ? input : input?.url || '';
    const method = init.method || input?.method || 'GET';
    const headers = new Headers(input?.headers || {});
    new Headers(init.headers || {}).forEach((value, key) => headers.set(key, value));
    Object.entries(window.__browaiExtraHeaders || {}).forEach(([key, value]) => headers.set(key, value));
    const started = Date.now();
    try {
      const response = await nativeFetch(input, { ...init, headers });
      cap(log.network, { id, url, method, status: response.status, type: 'fetch', durationMs: Date.now() - started, ts: Date.now() });
      if (/\/api\//i.test(url)) {
        response.clone().text().then(body => { log.responses[id] = { id, url, method, status: response.status, body: body.slice(0, 200000), ts: Date.now() }; const keys=Object.keys(log.responses); if(keys.length>300) delete log.responses[keys[0]]; }).catch(() => {});
      }
      return response;
    } catch (error) {
      cap(log.network, { id, url, method, error: String(error), type: 'fetch', durationMs: Date.now() - started, ts: Date.now() });
      throw error;
    }
  };
  const nativeOpen = XMLHttpRequest.prototype.open;
  const nativeSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function(method, url, ...rest) { this.__browaiMeta = { id: requestId(), method, url, started: 0 }; return nativeOpen.call(this, method, url, ...rest); };
  XMLHttpRequest.prototype.send = function(body) {
    const meta = this.__browaiMeta || { id: requestId(), method: 'GET', url: '', started: 0 };
    meta.started = Date.now();
    this.addEventListener('loadend', () => {
      cap(log.network, { id: meta.id, url: String(meta.url), method: meta.method, status: this.status, type: 'xhr', durationMs: Date.now() - meta.started, ts: Date.now() });
        if (/\/api\//i.test(String(meta.url))) {
        try { log.responses[meta.id] = { id: meta.id, url: String(meta.url), method: meta.method, status: this.status, body: String(this.responseText || '').slice(0, 200000), ts: Date.now() }; const keys=Object.keys(log.responses); if(keys.length>300) delete log.responses[keys[0]]; } catch (_) {}
      }
    }, { once: true });
    Object.entries(window.__browaiExtraHeaders || {}).forEach(([key, value]) => { try { this.setRequestHeader(key, value); } catch (_) {} });
    return nativeSend.call(this, body);
  };
  const NativeWebSocket = window.WebSocket;
  window.WebSocket = new Proxy(NativeWebSocket, {
    construct(Target, args) {
      const socket = new Target(...args);
      const url = String(args[0] || '');
      socket.addEventListener('open', () => cap(log.ws, { url, direction: 'open', ts: Date.now() }));
      socket.addEventListener('message', event => cap(log.ws, { url, direction: 'received', data: String(event.data).slice(0, 20000), ts: Date.now() }));
      socket.addEventListener('close', event => cap(log.ws, { url, direction: 'close', code: event.code, ts: Date.now() }));
      const nativeSend = socket.send.bind(socket);
      socket.send = data => { cap(log.ws, { url, direction: 'sent', data: String(data).slice(0, 20000), ts: Date.now() }); return nativeSend(data); };
      return socket;
    }
  });
})();
"#;

#[derive(Default)]
pub(crate) struct AppState {
    views: Mutex<HashMap<u64, String>>,
    active_view: Mutex<Option<u64>>,
    browser_hidden: Mutex<bool>,
    extra_headers: Mutex<HashMap<String, String>>,
    next_id: AtomicU64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TabUpdated {
    view_id: u64,
    data: Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TabLoading {
    view_id: u64,
    loading: bool,
}

fn label_for(view_id: u64) -> String {
    format!("tab-{view_id}")
}

fn view_for(app: &AppHandle, view_id: u64) -> Result<Webview, String> {
    app.get_webview(&label_for(view_id))
        .ok_or_else(|| format!("No existe la pestaña {view_id}"))
}

fn parse_browser_url(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|error| format!("URL inválida: {error}"))?;
    if !matches!(url.scheme(), "http" | "https" | "about") {
        return Err("Solo se permiten URLs HTTP, HTTPS y about:blank".into());
    }
    if url.scheme() == "about" && url.as_str() != "about:blank" {
        return Err("Solo se permite about:blank".into());
    }
    Ok(url)
}

fn run_on_main(app: &AppHandle, callback: impl FnOnce() -> Result<(), String> + Send + 'static) -> Result<(), String> {
    let (sender, receiver) = mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = sender.send(callback());
    })
    .map_err(|error| error.to_string())?;
    receiver
        .recv_timeout(Duration::from_secs(20))
        .map_err(|error| format!("La operación de vista nativa no respondió: {error}"))?
}

fn create_browser_view(app: &AppHandle, state: &Arc<AppState>, view_id: u64, address: &str) -> Result<(), String> {
    let url = parse_browser_url(address)?;
    let state_for_main = Arc::clone(state);
    let app_for_main = app.clone();
    run_on_main(app, move || {
        let label = label_for(view_id);
        if app_for_main.get_webview(&label).is_some() {
            state_for_main.views.lock().map_err(|error| error.to_string())?.insert(view_id, label);
            return Ok(());
        }

        let window = app_for_main
            .get_window("main")
            .ok_or_else(|| "No se encontró la ventana principal".to_string())?;
        let window_size = window.inner_size().map_err(|error| error.to_string())?;
        let scale = window.scale_factor().map_err(|error| error.to_string())?;
        let logical = window_size.to_logical::<f64>(scale);
        let size = LogicalSize::new(logical.width, (logical.height - TOOLBAR_HEIGHT).max(0.0));
        let app_for_load = app_for_main.clone();
        let app_for_title = app_for_main.clone();
        let app_for_download = app_for_main.clone();
        let extra_headers = state_for_main.extra_headers.lock().map_err(|error| error.to_string())?.clone();
        let headers_literal = serde_json::to_string(&extra_headers).map_err(|error| error.to_string())?;
        let initialization_script = format!(
            "{}\nwindow.__browaiPendingExtraHeaders={};\n{}",
            include_str!("compatibility.js"), headers_literal, PAGE_INSTRUMENTATION
        );
        let builder = WebviewBuilder::new(label.clone(), WebviewUrl::External(url))
            .profile_identifier(PROFILE_ID)
            .initialization_script(initialization_script)
            .on_navigation(|target| matches!(target.scheme(), "http" | "https") || target.as_str() == "about:blank")
            .on_page_load(move |webview, payload| {
                let loading = matches!(payload.event(), PageLoadEvent::Started);
                let _ = app_for_load.emit_to("ui", "tab-loading", TabLoading { view_id, loading });
                if !loading {
                    let event_app = app_for_load.clone();
                    let event_url = payload.url().to_string();
                    let _ = webview.eval_with_callback("document.title", move |raw_title| {
                        let title = serde_json::from_str::<String>(&raw_title).unwrap_or(raw_title);
                        let _ = event_app.emit_to("ui", "tab-updated", TabUpdated {
                            view_id,
                            data: json!({ "title": title, "url": event_url }),
                        });
                    });
                }
            })
            .on_document_title_changed(move |webview, title| {
                let address = webview.url().map(|url| url.to_string()).unwrap_or_default();
                let _ = app_for_title.emit_to("ui", "tab-updated", TabUpdated {
                    view_id,
                    data: json!({ "title": title, "url": address }),
                });
            })
            .on_download(move |_webview, event| {
                match event {
                    DownloadEvent::Requested { url, destination } => {
                        let directory = app_for_download.path().download_dir().unwrap_or_else(|_| std::env::temp_dir());
                        let filename = url.path_segments().and_then(|mut parts| parts.next_back()).filter(|name| !name.is_empty()).unwrap_or("download");
                        *destination = directory.join(filename);
                        let _ = app_for_download.emit_to("ui", "download-started", json!({"fileName": filename, "url": url.to_string()}));
                    }
                    DownloadEvent::Finished { url, path, success } => {
                        let filename = path.as_ref().and_then(|value| value.file_name()).and_then(|value| value.to_str()).unwrap_or("download").to_string();
                        let saved_path = path.map(|value| value.to_string_lossy().to_string());
                        let event_name = if success { "download-completed" } else { "download-failed" };
                        let _ = app_for_download.emit_to("ui", event_name, json!({"fileName": filename, "url": url.to_string(), "path": saved_path}));
                    }
                    _ => {}
                }
                true
            });

        let webview = window
            .add_child(builder, LogicalPosition::new(0.0, TOOLBAR_HEIGHT), size)
            .map_err(|error| error.to_string())?;
        let is_active = *state_for_main.active_view.lock().map_err(|error| error.to_string())? == Some(view_id);
        let hidden = *state_for_main.browser_hidden.lock().map_err(|error| error.to_string())?;
        if !is_active || hidden {
            let _ = webview.hide();
        }
        state_for_main.views.lock().map_err(|error| error.to_string())?.insert(view_id, label);
        Ok(())
    })
}

fn resize_browser_views(app: &AppHandle) -> Result<(), String> {
    let window = app.get_window("main").ok_or_else(|| "No se encontró la ventana principal".to_string())?;
    let physical = window.inner_size().map_err(|error| error.to_string())?;
    let scale = window.scale_factor().map_err(|error| error.to_string())?;
    let logical = physical.to_logical::<f64>(scale);
    let state = app.state::<Arc<AppState>>();
    let active = *state.active_view.lock().map_err(|error| error.to_string())?;
    let hidden = *state.browser_hidden.lock().map_err(|error| error.to_string())?;
    let views = state.views.lock().map_err(|error| error.to_string())?.keys().copied().collect::<Vec<_>>();
    for id in views {
        if let Ok(view) = view_for(app, id) {
            let _ = view.set_position(LogicalPosition::new(0.0, TOOLBAR_HEIGHT));
            let _ = view.set_size(LogicalSize::new(logical.width, (logical.height - TOOLBAR_HEIGHT).max(0.0)));
            if active == Some(id) && !hidden { let _ = view.show(); } else { let _ = view.hide(); }
        }
    }
    Ok(())
}

fn eval_expression(view: &Webview, expression: &str) -> Result<Value, String> {
    let (sender, receiver) = mpsc::channel();
    view.eval_with_callback(expression.to_string(), move |value| { let _ = sender.send(value); })
        .map_err(|error| error.to_string())?;
    let raw = receiver.recv_timeout(Duration::from_secs(10)).map_err(|error| error.to_string())?;
    let outer = serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw));
    if let Some(inner) = outer.as_str() {
        Ok(serde_json::from_str::<Value>(inner).unwrap_or_else(|_| Value::String(inner.to_string())))
    } else {
        Ok(outer)
    }
}

pub(crate) fn evaluate(view: &Webview, source: &str) -> Result<Value, String> {
    let key = format!("__browai_eval_{}", uuid::Uuid::new_v4().simple());
    let key_literal = serde_json::to_string(&key).map_err(|error| error.to_string())?;
    let source_literal = serde_json::to_string(source).map_err(|error| error.to_string())?;
    let start = format!(
        "window[{key_literal}]={{done:false}};(async()=>{{try{{window[{key_literal}].value=await (async()=>eval({source_literal}))()}}catch(error){{window[{key_literal}].error=String(error)}}finally{{window[{key_literal}].done=true}}}})()"
    );
    view.eval(start).map_err(|error| error.to_string())?;
    let check = format!("JSON.stringify(window[{key_literal}] ?? null)");
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        if std::time::Instant::now() >= deadline { return Err("JavaScript excedió el tiempo límite".into()); }
        if let Ok(value) = eval_expression(view, &check) {
            if value.get("done").and_then(Value::as_bool) == Some(true) {
                let _ = view.eval(format!("delete window[{key_literal}]"));
                if let Some(error) = value.get("error").and_then(Value::as_str) { return Err(error.to_string()); }
                return Ok(value.get("value").cloned().unwrap_or(Value::Null));
            }
        }
        thread::sleep(Duration::from_millis(40));
    }
}

fn current_id(state: &AppState, requested: Option<u64>) -> Result<u64, String> {
    requested.or(*state.active_view.lock().map_err(|error| error.to_string())?)
        .ok_or_else(|| "No hay una pestaña activa".into())
}

fn unique_view_id(state: &AppState) -> u64 {
    let base = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    let mut candidate = base.max(state.next_id.fetch_add(1, Ordering::Relaxed) + 1);
    if let Ok(views) = state.views.lock() {
        while views.contains_key(&candidate) { candidate = candidate.saturating_add(1); }
    }
    candidate
}

fn switch_view_impl(app: &AppHandle, state: &Arc<AppState>, view_id: u64) -> Result<(), String> {
    let app = app.clone();
    let state = Arc::clone(state);
    run_on_main(&app.clone(), move || {
        let target = view_for(&app, view_id)?;
        let ids = state.views.lock().map_err(|error| error.to_string())?.keys().copied().collect::<Vec<_>>();
        for id in ids {
            if let Ok(view) = view_for(&app, id) {
                if id == view_id && !*state.browser_hidden.lock().map_err(|error| error.to_string())? {
                    let _ = view.show();
                    let _ = view.set_focus();
                } else { let _ = view.hide(); }
            }
        }
        *state.active_view.lock().map_err(|error| error.to_string())? = Some(view_id);
        let _ = target.set_position(LogicalPosition::new(0.0, TOOLBAR_HEIGHT));
        resize_browser_views(&app)?;
        Ok(())
    })
}

#[tauri::command(rename_all = "camelCase")]
async fn create_view(app: AppHandle, state: State<'_, Arc<AppState>>, view_id: u64, url: String) -> Result<(), String> {
    create_browser_view(&app, state.inner(), view_id, &url)
}

#[tauri::command(rename_all = "camelCase")]
async fn switch_view(app: AppHandle, state: State<'_, Arc<AppState>>, view_id: u64) -> Result<(), String> {
    switch_view_impl(&app, state.inner(), view_id)
}

#[tauri::command(rename_all = "camelCase")]
async fn navigate_to(app: AppHandle, state: State<'_, Arc<AppState>>, view_id: u64, url: String) -> Result<(), String> {
    let _ = state;
    let url = parse_browser_url(&url)?;
    view_for(&app, view_id)?.navigate(url).map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
async fn close_view(app: AppHandle, state: State<'_, Arc<AppState>>, view_id: u64) -> Result<(), String> {
    let app_for_main = app.clone();
    let state = state.inner().clone();
    run_on_main(&app, move || {
        if let Ok(view) = view_for(&app_for_main, view_id) { view.close().map_err(|error| error.to_string())?; }
        state.views.lock().map_err(|error| error.to_string())?.remove(&view_id);
        let mut active = state.active_view.lock().map_err(|error| error.to_string())?;
        if *active == Some(view_id) { *active = None; }
        Ok(())
    })
}

#[tauri::command(rename_all = "camelCase")]
async fn navigate_back(app: AppHandle, view_id: u64) -> Result<bool, String> {
    let view = view_for(&app, view_id)?;
    let can = evaluate(&view, "history.length > 1")?.as_bool().unwrap_or(false);
    if can { view.eval("history.back()".to_string()).map_err(|error| error.to_string())?; }
    Ok(can)
}

#[tauri::command(rename_all = "camelCase")]
async fn navigate_forward(app: AppHandle, view_id: u64) -> Result<bool, String> {
    let view = view_for(&app, view_id)?;
    view.eval("history.forward()".to_string()).map_err(|error| error.to_string())?;
    Ok(true)
}

#[tauri::command(rename_all = "camelCase")]
async fn reload_page(app: AppHandle, view_id: u64) -> Result<(), String> {
    view_for(&app, view_id)?.reload().map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
async fn can_go_back(app: AppHandle, view_id: u64) -> Result<bool, String> {
    evaluate(&view_for(&app, view_id)?, "history.length > 1").map(|value| value.as_bool().unwrap_or(false))
}

#[tauri::command(rename_all = "camelCase")]
async fn can_go_forward(app: AppHandle, view_id: u64) -> Result<bool, String> {
    Ok(false)
}

#[tauri::command(rename_all = "camelCase")]
async fn execute_js(app: AppHandle, state: State<'_, Arc<AppState>>, view_id: Option<u64>, script: String) -> Result<Value, String> {
    let id = current_id(state.inner(), view_id)?;
    evaluate(&view_for(&app, id)?, &script)
}

#[tauri::command(rename_all = "camelCase")]
async fn get_page_source(app: AppHandle, state: State<'_, Arc<AppState>>, view_id: Option<u64>) -> Result<String, String> {
    let id = current_id(state.inner(), view_id)?;
    evaluate(&view_for(&app, id)?, "document.documentElement.outerHTML")?
        .as_str().map(str::to_string).ok_or_else(|| "No se pudo leer el HTML".into())
}

#[tauri::command(rename_all = "camelCase")]
async fn get_current_info(app: AppHandle, state: State<'_, Arc<AppState>>, view_id: Option<u64>) -> Result<Value, String> {
    let id = current_id(state.inner(), view_id)?;
    let view = view_for(&app, id)?;
    let url = view.url().map_err(|error| error.to_string())?.to_string();
    let title = evaluate(&view, "document.title")?.as_str().unwrap_or_default().to_string();
    Ok(json!({"viewId": id, "url": url, "title": title}))
}

#[tauri::command]
async fn list_views(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<Vec<Value>, String> {
    let active = *state.active_view.lock().map_err(|error| error.to_string())?;
    let ids = state.views.lock().map_err(|error| error.to_string())?.keys().copied().collect::<Vec<_>>();
    let mut tabs = Vec::new();
    for id in ids {
        if let Ok(view) = view_for(&app, id) {
            let url = view.url().map(|value| value.to_string()).unwrap_or_default();
            let title = evaluate(&view, "document.title").ok().and_then(|value| value.as_str().map(str::to_string)).unwrap_or_default();
            tabs.push(json!({"viewId": id, "url": url, "title": title, "active": active == Some(id)}));
        }
    }
    Ok(tabs)
}

#[tauri::command(rename_all = "camelCase")]
async fn wait_for_navigation(app: AppHandle, state: State<'_, Arc<AppState>>, view_id: Option<u64>, timeout: Option<u64>) -> Result<bool, String> {
    let id = current_id(state.inner(), view_id)?;
    let view = view_for(&app, id)?;
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout.unwrap_or(15000).min(60000));
    while std::time::Instant::now() < deadline {
        if evaluate(&view, "document.readyState")?.as_str() == Some("complete") { return Ok(true); }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(false)
}

#[tauri::command(rename_all = "camelCase")]
async fn get_cookies(app: AppHandle, state: State<'_, Arc<AppState>>, url: Option<String>) -> Result<Vec<Value>, String> {
    let id = current_id(state.inner(), None)?;
    let view = view_for(&app, id)?;
    let cookies = if let Some(url) = url {
        view.cookies_for_url(Url::parse(&url).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?
    } else { view.cookies().map_err(|error| error.to_string())? };
    Ok(cookies.into_iter().map(|cookie| json!({
        "name": cookie.name(), "value": cookie.value(), "domain": cookie.domain(), "path": cookie.path(),
        "secure": cookie.secure().unwrap_or(false), "httpOnly": cookie.http_only().unwrap_or(false),
        "sameSite": cookie.same_site().map(|value| format!("{value:?}"))
    })).collect())
}

#[tauri::command(rename_all = "camelCase")]
async fn set_cookie(app: AppHandle, state: State<'_, Arc<AppState>>, details: Value) -> Result<(), String> {
    let id = current_id(state.inner(), None)?;
    let name = details.get("name").and_then(Value::as_str).ok_or("Falta el nombre de la cookie")?;
    let value = details.get("value").and_then(Value::as_str).unwrap_or_default();
    let mut raw = format!("{name}={value}");
    if let Some(domain) = details.get("domain").and_then(Value::as_str) { raw.push_str(&format!("; Domain={domain}")); }
    let path = details.get("path").and_then(Value::as_str).unwrap_or("/");
    raw.push_str(&format!("; Path={path}"));
    if details.get("secure").and_then(Value::as_bool).unwrap_or(false) { raw.push_str("; Secure"); }
    if details.get("httpOnly").and_then(Value::as_bool).unwrap_or(false) { raw.push_str("; HttpOnly"); }
    let cookie = Cookie::parse(raw).map_err(|error| error.to_string())?.into_owned();
    view_for(&app, id)?.set_cookie(cookie).map_err(|error| error.to_string())
}

#[tauri::command]
async fn clear_cookies(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let id = current_id(state.inner(), None)?;
    let view = view_for(&app, id)?;
    let cookies = view.cookies().map_err(|error| error.to_string())?;
    for cookie in cookies { view.delete_cookie(cookie).map_err(|error| error.to_string())?; }
    Ok(())
}

#[tauri::command]
async fn clear_browsing_data(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let ids = state.views.lock().map_err(|error| error.to_string())?.keys().copied().collect::<Vec<_>>();
    if let Some(id) = ids.first() { view_for(&app, *id)?.clear_all_browsing_data().map_err(|error| error.to_string())?; }
    Ok(())
}

#[tauri::command]
async fn get_cache_size() -> Result<u64, String> { Err("Tauri no expone el tamaño del caché del WebView".into()) }

#[tauri::command]
async fn setup_downloads() -> Result<bool, String> { Ok(true) }

fn data_file(app: &AppHandle, key: &str) -> Result<PathBuf, String> {
    if key.is_empty() || !key.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_')) {
        return Err("La clave de almacenamiento no es válida".into());
    }
    let directory = app.path().app_data_dir().map_err(|error| error.to_string())?.join("BrowserData");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    Ok(directory.join(format!("{key}.json")))
}

#[tauri::command(rename_all = "camelCase")]
async fn save_data(app: AppHandle, key: String, data: Value) -> Result<(), String> {
    let path = data_file(&app, &key)?;
    fs::write(path, serde_json::to_vec_pretty(&data).map_err(|error| error.to_string())?).map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
async fn load_data(app: AppHandle, key: String) -> Result<Option<Value>, String> {
    let path = data_file(&app, &key)?;
    if !path.exists() { return Ok(None); }
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    serde_json::from_slice(&bytes).map(Some).map_err(|error| error.to_string())
}

#[tauri::command(rename_all = "camelCase")]
async fn set_extra_headers(app: AppHandle, state: State<'_, Arc<AppState>>, headers: HashMap<String, String>) -> Result<(), String> {
    *state.extra_headers.lock().map_err(|error| error.to_string())? = headers.clone();
    let literal = serde_json::to_string(&headers).map_err(|error| error.to_string())?;
    for id in state.views.lock().map_err(|error| error.to_string())?.keys().copied().collect::<Vec<_>>() {
        let _ = view_for(&app, id)?.eval(format!("window.__browaiExtraHeaders={literal}"));
    }
    Ok(())
}

#[tauri::command]
async fn clear_extra_headers(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.extra_headers.lock().map_err(|error| error.to_string())?.clear();
    let ids = state.views.lock().map_err(|error| error.to_string())?.keys().copied().collect::<Vec<_>>();
    for id in ids {
        if let Ok(view) = view_for(&app, id) {
            let _ = view.eval("window.__browaiExtraHeaders={}".to_string());
        }
    }
    Ok(())
}

#[tauri::command]
async fn get_network_log(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<Value, String> {
    let id = current_id(state.inner(), None)?;
    evaluate(&view_for(&app, id)?, "window.__browaiLogs?.network || []")
}

#[tauri::command]
async fn clear_network_log(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let id = current_id(state.inner(), None)?;
    let _ = evaluate(&view_for(&app, id)?, "window.__browaiLogs.network = []")?;
    Ok(())
}

#[tauri::command]
async fn get_ws_log(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<Value, String> {
    let id = current_id(state.inner(), None)?;
    evaluate(&view_for(&app, id)?, "window.__browaiLogs?.ws || []")
}

#[tauri::command]
async fn clear_ws_log(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let id = current_id(state.inner(), None)?;
    let _ = evaluate(&view_for(&app, id)?, "window.__browaiLogs.ws = []")?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn get_response_body(app: AppHandle, state: State<'_, Arc<AppState>>, view_id: Option<u64>, request_id: String) -> Result<Value, String> {
    let id = current_id(state.inner(), view_id)?;
    let key = serde_json::to_string(&request_id).map_err(|error| error.to_string())?;
    evaluate(&view_for(&app, id)?, &format!("window.__browaiLogs?.responses?.[{key}] || null"))
}

#[tauri::command(rename_all = "camelCase")]
async fn devtools_command(_view_id: Option<u64>, _method: Option<String>, _params: Option<Value>) -> Result<Value, String> {
    Err("El protocolo CDP no está disponible en la API pública de Tauri".into())
}

#[tauri::command(rename_all = "camelCase")]
async fn screenshot(_view_id: Option<u64>) -> Result<Value, String> {
    Err("La captura nativa de una vista web requiere un adaptador específico por sistema operativo".into())
}

#[tauri::command]
async fn hide_browser_view(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    *state.browser_hidden.lock().map_err(|error| error.to_string())? = true;
    if let Some(id) = *state.active_view.lock().map_err(|error| error.to_string())? { view_for(&app, id)?.hide().map_err(|error| error.to_string())?; }
    Ok(())
}

#[tauri::command]
async fn show_browser_view(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    *state.browser_hidden.lock().map_err(|error| error.to_string())? = false;
    if let Some(id) = *state.active_view.lock().map_err(|error| error.to_string())? { view_for(&app, id)?.show().map_err(|error| error.to_string())?; }
    Ok(())
}

pub(crate) fn control_dispatch(app: &AppHandle, path: &str, params: Value) -> Result<Value, String> {
    let state = app.state::<Arc<AppState>>();
    let id = || current_id(state.inner(), params.get("viewId").and_then(Value::as_u64));
    match path {
        "/health" => Ok(json!({"ok": true, "views": state.views.lock().map_err(|error| error.to_string())?.len(), "currentViewId": *state.active_view.lock().map_err(|error| error.to_string())?})),
        "/navigate" => {
            let view_id = params.get("viewId").and_then(Value::as_u64).or(*state.active_view.lock().map_err(|error| error.to_string())?).unwrap_or_else(|| unique_view_id(state.inner()));
            let url = params.get("url").and_then(Value::as_str).ok_or("Falta la URL")?;
            if app.get_webview(&label_for(view_id)).is_none() { create_browser_view(app, state.inner(), view_id, url)?; }
            else { view_for(app, view_id)?.navigate(parse_browser_url(url)?).map_err(|error| error.to_string())?; }
            if *state.active_view.lock().map_err(|error| error.to_string())? == Some(view_id) { switch_view_impl(app, state.inner(), view_id)?; }
            Ok(json!({"ok": true, "viewId": view_id}))
        }
        "/execute" => {
            let view_id = id()?;
            let script = params.get("script").and_then(Value::as_str).ok_or("Falta el JavaScript")?;
            Ok(json!({"ok": true, "result": evaluate(&view_for(app, view_id)?, script)?}))
        }
        "/source" => {
            let view_id = id()?;
            Ok(json!({"ok": true, "source": evaluate(&view_for(app, view_id)?, "document.documentElement.outerHTML")?}))
        }
        "/info" => {
            let view_id = id()?;
            let view = view_for(app, view_id)?;
            Ok(json!({"ok": true, "viewId": view_id, "url": view.url().map_err(|error| error.to_string())?.to_string(), "title": evaluate(&view, "document.title")?}))
        }
        "/tabs" => Ok(json!({"ok": true, "tabs": list_views_sync(app, state.inner())?})),
        "/new-tab" => {
            let view_id = unique_view_id(state.inner());
            let url = params.get("url").and_then(Value::as_str).unwrap_or("about:blank");
            create_browser_view(app, state.inner(), view_id, url)?;
            switch_view_impl(app, state.inner(), view_id)?;
            let _ = app.emit_to("ui", "mcp-new-tab", json!({"viewId": view_id, "url": url}));
            Ok(json!({"ok": true, "viewId": view_id}))
        }
        "/switch-tab" => { let view_id = params.get("viewId").and_then(Value::as_u64).ok_or("Falta viewId")?; switch_view_impl(app, state.inner(), view_id)?; Ok(json!({"ok": true})) }
        "/close-tab" => { let view_id = params.get("viewId").and_then(Value::as_u64).ok_or("Falta viewId")?; close_view_sync(app, state.inner(), view_id)?; Ok(json!({"ok": true})) }
        "/back" => { let view = view_for(app, id()?)?; let can = evaluate(&view, "history.length > 1")?.as_bool().unwrap_or(false); if can { view.eval("history.back()".to_string()).map_err(|error| error.to_string())?; } Ok(json!({"ok": can})) }
        "/forward" => { let view = view_for(app, id()?)?; view.eval("history.forward()".to_string()).map_err(|error| error.to_string())?; Ok(json!({"ok": true})) }
        "/reload" => { let view = view_for(app, id()?)?; view.reload().map_err(|error| error.to_string())?; Ok(json!({"ok": true})) }
        "/wait-navigation" => {
            let view = view_for(app, id()?)?;
            let timeout = params.get("timeout").and_then(Value::as_u64).unwrap_or(15000).min(60000);
            let deadline = std::time::Instant::now() + Duration::from_millis(timeout);
            while std::time::Instant::now() < deadline { if evaluate(&view, "document.readyState")?.as_str() == Some("complete") { return Ok(json!({"ok": true, "loaded": true})); } thread::sleep(Duration::from_millis(100)); }
            Ok(json!({"ok": true, "loaded": false}))
        }
        "/cookies" => {
            let view = view_for(app, id()?)?;
            let cookies = if let Some(url) = params.get("url").and_then(Value::as_str) { view.cookies_for_url(Url::parse(url).map_err(|error| error.to_string())?).map_err(|error| error.to_string())? } else { view.cookies().map_err(|error| error.to_string())? };
            Ok(json!({"ok": true, "cookies": cookies.into_iter().map(|cookie| json!({"name":cookie.name(),"value":cookie.value(),"domain":cookie.domain(),"path":cookie.path(),"secure":cookie.secure(),"httpOnly":cookie.http_only()})).collect::<Vec<_>>() }))
        }
        "/clear-cookies" => { clear_cookies_sync(app, state.inner())?; Ok(json!({"ok": true})) }
        "/set-cookie" => { set_cookie_sync(app, state.inner(), params)?; Ok(json!({"ok": true})) }
        "/network-log" => Ok(json!({"ok": true, "entries": evaluate(&view_for(app, id()?)?, "window.__browaiLogs?.network || []")?})),
        "/clear-network-log" => { let _ = evaluate(&view_for(app, id()?)?, "window.__browaiLogs.network = []")?; Ok(json!({"ok": true})) }
        "/ws-log" => Ok(json!({"ok": true, "frames": evaluate(&view_for(app, id()?)?, "window.__browaiLogs?.ws || []")?})),
        "/clear-ws-log" => { let _ = evaluate(&view_for(app, id()?)?, "window.__browaiLogs.ws = []")?; Ok(json!({"ok": true})) }
        "/api-responses" => {
            let view = view_for(app, id()?)?;
            let mut entries = evaluate(&view, "Object.values(window.__browaiLogs?.responses || {})")?.as_array().cloned().unwrap_or_default();
            if let Some(filter) = params.get("filter").and_then(Value::as_str) { entries.retain(|entry| entry.get("url").and_then(Value::as_str).unwrap_or("").contains(filter)); }
            if let Some(method) = params.get("method").and_then(Value::as_str) { entries.retain(|entry| entry.get("method").and_then(Value::as_str).unwrap_or("").eq_ignore_ascii_case(method)); }
            entries.sort_by_key(|entry| std::cmp::Reverse(entry.get("ts").and_then(Value::as_u64).unwrap_or_default()));
            let count = entries.len(); let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100).min(500) as usize; entries.truncate(limit);
            Ok(json!({"ok": true, "count": count, "entries": entries}))
        }
        "/clear-api-responses" => { let _ = evaluate(&view_for(app, id()?)?, "window.__browaiLogs.responses = {}")?; Ok(json!({"ok": true})) }
        "/dump-storage" => {
            let script = "(() => { const read = storage => { const out = {}; try { for (let i=0;i<storage.length;i++) { const key=storage.key(i); out[key]=storage.getItem(key); } } catch (_) {} return out; }; const meta={}; document.querySelectorAll('meta[name],meta[property]').forEach(item=>meta[item.name||item.getAttribute('property')]=item.content); return {localStorage:read(localStorage),sessionStorage:read(sessionStorage),meta,scriptSrcs:[...document.querySelectorAll('script[src]')].map(item=>item.src).slice(0,50)}; })()";
            let value = evaluate(&view_for(app, id()?)?, script)?; let mut result = json!({"ok": true}); if let (Some(target), Some(source)) = (result.as_object_mut(), value.as_object()) { target.extend(source.clone()); } Ok(result)
        }
        "/scan-js-endpoints" => {
            let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(8).min(30);
            let script = format!("(async()=>{{const scripts=[...document.querySelectorAll('script[src]')].map(s=>s.src).filter(s=>s&&!/google|analytics|sentry/i.test(s));const endpoints=new Set();const patterns=[/['\\\"](\\/api\\/[^'\\\"?#\\s]{{3,80}})['\\\"]/g,/fetch\\(['\\\"](\\/[^'\\\"?#\\s]{{5,80}})['\\\"]/g,/axios\\.[a-z]+\\(['\\\"](\\/[^'\\\"?#\\s]{{5,80}})['\\\"]/g];for(const src of scripts.slice(0,{limit})){{try{{const text=await(await fetch(src)).text();for(const pattern of patterns){{const re=new RegExp(pattern.source,pattern.flags);let m;while((m=re.exec(text))!==null)if(m[1])endpoints.add(m[1]);}}}}catch(_){{}}}}return {{scriptsScanned:Math.min(scripts.length,{limit}),totalScripts:scripts.length,endpoints:[...endpoints].sort()}}}})()", limit=limit);
            Ok(json!({"ok": true, "result": evaluate(&view_for(app, id()?)?, &script)?}))
        }
        "/fuzz-idor" => {
            let template = params.get("urlTemplate").and_then(Value::as_str).ok_or("Falta urlTemplate")?;
            let ids = params.get("ids").and_then(Value::as_array).cloned().ok_or("Falta ids")?;
            if ids.len() > 50 { return Err("El límite de IDs para una ejecución es 50".into()); }
            let method = params.get("method").and_then(Value::as_str).unwrap_or("GET");
            let body = params.get("body").cloned().unwrap_or(Value::Null);
            let script = format!("(async()=>{{const template={};const ids={};const method={};const body={};const results=[];for(const id of ids){{const url=template.replace('{{ID}}',encodeURIComponent(String(id)));try{{const response=await fetch(url,{{method,credentials:'include',headers:{{'Content-Type':'application/json'}},...(body===null?{{}}:{{body:typeof body==='string'?body:JSON.stringify(body)}})}});results.push({{id,url,status:response.status,body:(await response.text()).slice(0,500)}})}}catch(error){{results.push({{id,url,error:String(error)}})}}}}return results}})()", serde_json::to_string(template).unwrap(), serde_json::to_string(&ids).unwrap(), serde_json::to_string(method).unwrap(), serde_json::to_string(&body).unwrap());
            Ok(json!({"ok": true, "results": evaluate(&view_for(app, id()?)?, &script)?}))
        }
        "/ws-scan-channels" => {
            let ws_url = params.get("wsUrl").and_then(Value::as_str).ok_or("Falta wsUrl")?;
            let token = params.get("token").and_then(Value::as_str).ok_or("Falta token")?;
            let channels = params.get("channels").and_then(Value::as_array).cloned().ok_or("Faltan channels")?;
            if channels.len() > 100 { return Err("El límite de canales por ejecución es 100".into()); }
            let wait_ms = params.get("waitMs").and_then(Value::as_u64).unwrap_or(10000).min(60000);
            let script = format!("(()=>{{const wsUrl={};const token={};const channels={};const waitMs={wait_ms};return new Promise(resolve=>{{const ws=new WebSocket(wsUrl+(wsUrl.includes('?')?'&':'?')+'cf_protocol_version=v2');let id=1;const pending={{}};const subscriptions={{}};const events=[];let finished=false;const finish=()=>{{if(finished)return;finished=true;try{{ws.close()}}catch(_){{}}resolve({{subs:subscriptions,events}})}};ws.onopen=()=>ws.send(JSON.stringify({{connect:{{token,name:'browai'}},id:id++}}));ws.onmessage=event=>{{try{{if(event.data==='{{}}'){{ws.send('{{}}');return}}const message=JSON.parse(event.data);if(message.connect&&!message.error)channels.forEach(channel=>{{const requestId=id++;pending[requestId]=channel;ws.send(JSON.stringify({{subscribe:{{channel}},id:requestId}}))}});if(message.id&&pending[message.id])subscriptions[pending[message.id]]=message.error?'DENIED:'+message.error.code:'GRANTED';if(message.push)events.push({{ts:new Date().toISOString(),channel:message.push.channel,data:message.push.pub?.data}})}}catch(error){{events.push({{error:String(error)}})}}}};ws.onerror=()=>{{subscriptions.error='ws_connect_failed';finish()}};setTimeout(finish,waitMs)}})}})()", serde_json::to_string(ws_url).unwrap(), serde_json::to_string(token).unwrap(), serde_json::to_string(&channels).unwrap());
            Ok(json!({"ok": true, "result": evaluate(&view_for(app, id()?)?, &script)?}))
        }
        "/set-headers" => { let headers = params.get("headers").and_then(Value::as_object).ok_or("Faltan headers")?; let headers = headers.iter().filter_map(|(key,value)|value.as_str().map(|value|(key.clone(),value.to_string()))).collect::<HashMap<_,_>>(); *state.extra_headers.lock().map_err(|error| error.to_string())? = headers.clone(); let literal=serde_json::to_string(&headers).map_err(|error|error.to_string())?; for view_id in state.views.lock().map_err(|error|error.to_string())?.keys().copied().collect::<Vec<_>>() { let _=view_for(app,view_id)?.eval(format!("window.__browaiExtraHeaders={literal}")); } Ok(json!({"ok":true,"active":headers,"scope":"fetch and XMLHttpRequest from the page"})) }
        "/clear-headers" => { state.extra_headers.lock().map_err(|error|error.to_string())?.clear(); for view_id in state.views.lock().map_err(|error|error.to_string())?.keys().copied().collect::<Vec<_>>() { let _=view_for(app,view_id)?.eval("window.__browaiExtraHeaders={}".to_string()); } Ok(json!({"ok":true})) }
        "/response-body" => { let view= view_for(app,id()?)?; let key=serde_json::to_string(params.get("requestId").and_then(Value::as_str).unwrap_or("" )).map_err(|error|error.to_string())?; Ok(json!({"ok":true,"body":evaluate(&view,&format!("window.__browaiLogs?.responses?.[{key}] || null"))?})) }
        "/devtools" => Err("La API pública de Tauri no ofrece comandos CDP arbitrarios".into()),
        "/screenshot" => Err("La captura nativa de una vista web requiere un adaptador específico por sistema operativo".into()),
        _ => Err(format!("Endpoint desconocido: {path}")),
    }
}

fn list_views_sync(app: &AppHandle, state: &AppState) -> Result<Vec<Value>, String> {
    let active = *state.active_view.lock().map_err(|error| error.to_string())?;
    let ids = state.views.lock().map_err(|error| error.to_string())?.keys().copied().collect::<Vec<_>>();
    let mut output = Vec::new();
    for id in ids { if let Ok(view) = view_for(app, id) { output.push(json!({"viewId":id,"url":view.url().map(|url|url.to_string()).unwrap_or_default(),"title":evaluate(&view,"document.title").unwrap_or(Value::Null),"active":active==Some(id)})); } }
    Ok(output)
}

fn close_view_sync(app: &AppHandle, state: &Arc<AppState>, view_id: u64) -> Result<(), String> {
    let app = app.clone(); let state = Arc::clone(state);
    run_on_main(&app.clone(), move || { if let Ok(view)=view_for(&app,view_id){view.close().map_err(|error|error.to_string())?;} state.views.lock().map_err(|error|error.to_string())?.remove(&view_id); let mut active=state.active_view.lock().map_err(|error|error.to_string())?; if *active==Some(view_id){*active=None;} Ok(()) })
}

fn set_cookie_sync(app: &AppHandle, state: &AppState, details: Value) -> Result<(), String> {
    let id=current_id(state,details.get("viewId").and_then(Value::as_u64))?; let name=details.get("name").and_then(Value::as_str).ok_or("Falta el nombre de la cookie")?; let value=details.get("value").and_then(Value::as_str).unwrap_or_default(); let mut raw=format!("{name}={value}"); if let Some(domain)=details.get("domain").and_then(Value::as_str){raw.push_str(&format!("; Domain={domain}"));} raw.push_str(&format!("; Path={}",details.get("path").and_then(Value::as_str).unwrap_or("/"))); if details.get("secure").and_then(Value::as_bool).unwrap_or(false){raw.push_str("; Secure");} if details.get("httpOnly").and_then(Value::as_bool).unwrap_or(false){raw.push_str("; HttpOnly");} let cookie=Cookie::parse(raw).map_err(|error|error.to_string())?.into_owned(); view_for(app,id)?.set_cookie(cookie).map_err(|error|error.to_string())
}

fn clear_cookies_sync(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let id=current_id(state,None)?;let view=view_for(app,id)?;let cookies=view.cookies().map_err(|error|error.to_string())?;for cookie in cookies{view.delete_cookie(cookie).map_err(|error|error.to_string())?;}Ok(())
}

pub fn run() {
    let app_state = Arc::new(AppState::default());
    tauri::Builder::default()
        .manage(Arc::clone(&app_state))
        .setup(move |app| {
            let window = tauri::Window::builder(app, "main")
                .title("BrowAI")
                .inner_size(1200.0, 800.0)
                .min_inner_size(800.0, 560.0)
                .build()?;
            let ui = WebviewBuilder::new("ui", WebviewUrl::App("index.html".into())).auto_resize();
            let size = window.inner_size()?;
            window.add_child(ui, LogicalPosition::new(0.0, 0.0), size)?;
            let handle = app.handle().clone();
            window.on_window_event(move |event| { if matches!(event, WindowEvent::Resized(_)) { let _ = resize_browser_views(&handle); } });
            mcp::start_control_server(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            create_view, switch_view, navigate_to, close_view, navigate_back, navigate_forward,
            reload_page, can_go_back, can_go_forward, execute_js, get_page_source, get_current_info,
            list_views, wait_for_navigation, get_cookies, set_cookie, clear_cookies, clear_browsing_data,
            get_cache_size, setup_downloads, save_data, load_data, set_extra_headers, clear_extra_headers,
            get_network_log, clear_network_log, get_ws_log, clear_ws_log, get_response_body, devtools_command,
            hide_browser_view, show_browser_view, screenshot
        ])
        .run(tauri::generate_context!())
        .expect("falló al iniciar BrowAI");
}
