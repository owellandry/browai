use serde_json::{json, Value};
use std::io::Read;
use std::thread;
use tauri::AppHandle;
use tiny_http::{Header, ListenAddr, Response, Server, StatusCode};
use tauri::Manager;
use url::Url;

pub fn start_control_server(app: AppHandle) {
    thread::spawn(move || {
        let server = match Server::http("127.0.0.1:0") {
            Ok(server) => server,
            Err(error) => { eprintln!("[BrowAI] No se pudo iniciar el puente MCP: {error}"); return; }
        };
        let port = match server.server_addr() {
            ListenAddr::IP(address) => address.port(),
            _ => { eprintln!("[BrowAI] El puente MCP no recibió un puerto TCP"); return; }
        };
        let token = uuid::Uuid::new_v4().to_string();
        let info_path = std::env::temp_dir().join("browai-control.json");
        let info = json!({ "port": port, "token": token, "pid": std::process::id() });
        if let Err(error) = std::fs::write(&info_path, serde_json::to_vec_pretty(&info).unwrap_or_default()) {
            eprintln!("[BrowAI] No se pudo guardar la conexión MCP: {error}");
            return;
        }
        eprintln!("[BrowAI] Puente MCP local disponible en 127.0.0.1:{port}");

        for mut request in server.incoming_requests() {
            let origin = request.headers().iter().find(|header| header.field.equiv("Origin")).map(|header| header.value.as_str()).unwrap_or_default();
            let local_origin = origin.is_empty() || Url::parse(origin).is_ok_and(|url| {
                url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
            });
            if !local_origin {
                let _ = request.respond(Response::from_string("Forbidden").with_status_code(StatusCode(403)));
                continue;
            }
            let authorization = request.headers().iter().find(|header| header.field.equiv("Authorization")).map(|header| header.value.as_str()).unwrap_or_default();
            if authorization != format!("Bearer {token}") {
                let _ = request.respond(json_response(json!({"error":"Unauthorized"}), 401));
                continue;
            }

            let mut body = String::new();
            if request.as_reader().take(1024 * 1024).read_to_string(&mut body).is_err() {
                let _ = request.respond(json_response(json!({"error":"Invalid request body"}), 400));
                continue;
            }
            let params: Value = if body.is_empty() {
                json!({})
            } else {
                match serde_json::from_str(&body) {
                    Ok(value) => value,
                    Err(_) => {
                        let _ = request.respond(json_response(json!({"error":"Invalid JSON body"}), 400));
                        continue;
                    }
                }
            };
            let path = request.url().split('?').next().unwrap_or(request.url()).to_string();
            let result = crate::control_dispatch(&app, &path, params);
            match result {
                Ok(value) => { let _ = request.respond(json_response(value, 200)); }
                Err(error) => { let _ = request.respond(json_response(json!({"error":error,"ok":false}), 501)); }
            }
        }
        let _ = std::fs::remove_file(info_path);
    });
}

fn json_response(value: Value, status: u16) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
    let header = Header::from_bytes("Content-Type", "application/json; charset=utf-8").expect("valid JSON header");
    Response::from_data(body).with_status_code(StatusCode(status)).with_header(header)
}
