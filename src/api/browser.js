import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

const eventListener = (name, callback, project) => {
  listen(name, (event) => {
    const payload = event.payload ?? {};
    if (project === 'tab') callback(payload.viewId, payload.data);
    else if (project === 'new-tab') callback(payload.viewId, payload.url);
    else if (project === 'loading') callback(payload.viewId, payload.loading);
    else callback(payload.data ?? payload);
  }).catch((error) => console.error(`No se pudo escuchar ${name}:`, error));
};

export const browserAPI = {
  createView: (viewId, url) => invoke('create_view', { viewId, url }),
  switchView: (viewId) => invoke('switch_view', { viewId }),
  navigateTo: (viewId, url) => invoke('navigate_to', { viewId, url }),
  closeView: (viewId) => invoke('close_view', { viewId }),
  navigateBack: (viewId) => invoke('navigate_back', { viewId }),
  navigateForward: (viewId) => invoke('navigate_forward', { viewId }),
  reloadPage: (viewId) => invoke('reload_page', { viewId }),
  canGoBack: (viewId) => invoke('can_go_back', { viewId }),
  canGoForward: (viewId) => invoke('can_go_forward', { viewId }),

  onTabUpdated: (callback) => eventListener('tab-updated', callback, 'tab'),
  onTabLoading: (callback) => eventListener('tab-loading', callback, 'loading'),
  onMcpNewTab: (callback) => eventListener('mcp-new-tab', callback, 'new-tab'),

  getCookies: (url) => invoke('get_cookies', { url }),
  setCookie: (details) => invoke('set_cookie', { details }),
  clearCookies: () => invoke('clear_cookies'),
  clearCache: () => invoke('clear_browsing_data'),
  clearBrowsingData: () => invoke('clear_browsing_data'),
  getCacheSize: () => invoke('get_cache_size'),

  saveData: (key, data) => invoke('save_data', { key, data }),
  loadData: (key) => invoke('load_data', { key }),
  setupDownloads: () => invoke('setup_downloads'),
  onDownloadStarted: (callback) => eventListener('download-started', callback),
  onDownloadProgress: (callback) => eventListener('download-progress', callback),
  onDownloadCompleted: (callback) => eventListener('download-completed', callback),
  onDownloadFailed: (callback) => eventListener('download-failed', callback),

  executeJs: (viewId, script) => invoke('execute_js', { viewId, script }),
  screenshot: (viewId) => invoke('screenshot', { viewId }),
  setExtraHeaders: (headers) => invoke('set_extra_headers', { headers }),
  clearExtraHeaders: () => invoke('clear_extra_headers'),
  getNetworkLog: () => invoke('get_network_log'),
  clearNetworkLog: () => invoke('clear_network_log'),
  getWsLog: () => invoke('get_ws_log'),
  clearWsLog: () => invoke('clear_ws_log'),
  getPageSource: (viewId) => invoke('get_page_source', { viewId }),
  getCurrentInfo: (viewId) => invoke('get_current_info', { viewId }),
  listViews: () => invoke('list_views'),
  waitForNavigation: (viewId, timeout) => invoke('wait_for_navigation', { viewId, timeout }),
  devtoolsCommand: (viewId, method, params) => invoke('devtools_command', { viewId, method, params }),
  getResponseBody: (viewId, requestId) => invoke('get_response_body', { viewId, requestId }),
  hideBrowserView: () => invoke('hide_browser_view'),
  showBrowserView: () => invoke('show_browser_view'),
};

export function installBrowserApi() {
  window.browserAPI = browserAPI;
}
