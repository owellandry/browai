# Compatibilidad del WebView

BrowAI muestra páginas dentro del WebView nativo de Tauri. Su motor y versión dependen del sistema operativo: WebView2 en Windows y WebKit en macOS/Linux. El comportamiento de una página puede cambiar entre plataformas o versiones del runtime.

## Sitios con protección anti-bot

Un sitio puede mostrar un reto o bloquear una solicitud por su política, la IP, las cookies o las características del WebView. BrowAI ejecuta un script de compatibilidad al comienzo de la página, pero no puede garantizar que una página protegida se abra. Las huellas y APIs disponibles varían entre WebView2 y WebKit, y Tauri no ofrece el protocolo CDP de Electron.

Para probar un servicio propio, usa su API de pruebas, una allowlist o un entorno de staging. Si el sitio requiere verificación humana, complétala en la ventana del navegador y respeta el resultado del sitio.

## Diagnóstico

1. Confirma que el mismo URL abre en el navegador del sistema.
2. Revisa si el perfil de BrowAI conserva cookies válidas; limpiarlas cerrará sesiones.
3. Asegúrate de que el WebView2 Runtime (Windows) o WebKit del sistema esté actualizado.
4. Prueba el sitio desde una red permitida y reduce la frecuencia de las solicitudes de automatización.
5. Si el destino es tuyo, revisa los logs MCP de `fetch`, XHR y WebSocket; no incluyen todos los requests internos del motor.

No se debe usar la rotación de identidad, la simulación de interacción ni otros mecanismos para ocultar automatización frente a controles de acceso del sitio.
