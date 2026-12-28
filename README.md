# BrowAI

BrowAI es un navegador de escritorio para Windows, macOS y Linux. La interfaz está hecha con React y Vite; Tauri administra la ventana, las vistas web nativas, los datos del perfil y los comandos locales. El servidor MCP conserva la integración con clientes de automatización.

## Funciones

- Pestañas nativas con navegación, recarga y títulos sincronizados.
- Búsqueda por Google, marcadores e historial guardados localmente.
- Cookies y perfil web persistentes entre sesiones.
- Descargas administradas por el WebView del sistema.
- Consola de desarrollo con registros de `fetch`, `XMLHttpRequest` y WebSocket instrumentados en la página.
- Control MCP por stdio: navegación, pestañas, JavaScript, HTML, cookies, almacenamiento, registros de red y pruebas de endpoints/IDOR/canales WebSocket.

La instrumentación de red registra actividad que pasa por `fetch`, XHR y WebSocket en la página. No inspecciona todos los recursos del motor ni expone el protocolo CDP de Chromium.

## Requisitos

- Node.js 18 o posterior y npm.
- Rust estable y Cargo.
- Requisitos de compilación de Tauri para el sistema operativo. En Windows se necesita WebView2 y las herramientas de compilación de Microsoft; Linux necesita WebKitGTK y sus paquetes de desarrollo; macOS necesita Xcode Command Line Tools.

## Desarrollo

```bash
npm install
npm run dev
```

El comando `dev` ejecuta `tauri dev`; Vite sirve la interfaz en `127.0.0.1:1420`.

## Compilación

```bash
npm run build
```

Los paquetes se generan en `src-tauri/target/release/bundle/`.

## MCP

El servidor MCP funciona sobre stdio y habla con la app Tauri mediante un API HTTP local efímero. La app enlaza el servicio a `127.0.0.1`, genera un token por ejecución y escribe la conexión en el directorio temporal del sistema. Inicia BrowAI antes de iniciar el servidor MCP.

```bash
npm run mcp:start
```

En `.mcp.json`, el ejecutable apunta a `mcp-server/index.mjs` relativo al directorio del proyecto para evitar una ruta de usuario fija.

## Notas de migración

- La vista del navegador se construye con la API multiwebview de escritorio de Tauri, que requiere la característica `unstable` de Tauri. La integración debe verificarse en cada plataforma de escritorio antes de distribuir una versión.
- Las pestañas comparten un perfil persistente. Tauri permite borrar todos los datos del perfil; el ajuste de limpieza elimina cookies, caché y almacenamiento local.
- El API pública de Tauri no ofrece comandos CDP arbitrarios ni captura de página equivalente a `capturePage` de Electron. Las herramientas MCP `devtools_command` y `screenshot` responden con un error explícito hasta que se añadan adaptadores nativos por plataforma.
- Los headers adicionales se aplican a `fetch` y XHR desde la página; no reescriben headers de navegación ni de todos los recursos del WebView.
- El WebView conserva un script de compatibilidad previo al primer script de cada página. El motor y las huellas varían por plataforma, por lo que BrowAI no garantiza el acceso a sitios protegidos por controles anti-bot.

## Estructura

```text
src/                  Interfaz React y componentes
src/api/browser.js    Puente React → comandos/eventos Tauri
src-tauri/            Aplicación Rust, vistas web y configuración Tauri
mcp-server/           Servidor MCP stdio y adaptador al API local
```

## Licencia

MIT.
