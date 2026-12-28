# Cuando un sitio detecta actividad automatizada

El mensaje de detección pertenece al sitio visitado. No indica necesariamente un error de BrowAI: los sitios pueden limitar solicitudes según sus reglas, la red, las cookies o las características del WebView nativo.

## Qué revisar

- Actualiza WebView2 en Windows o el WebKit del sistema en macOS/Linux.
- Comprueba si el sitio tiene una API de pruebas o un entorno de staging.
- Si es una aplicación propia, revisa sus logs y autoriza explícitamente el entorno de pruebas.
- Si la sesión quedó inválida, limpia las cookies desde Configuración y vuelve a iniciar sesión.
- Reduce la frecuencia de solicitudes y deja que el sitio complete sus verificaciones.

BrowAI no incorpora una garantía para pasar Cloudflare u otros sistemas anti-bot. Si el sitio solicita una verificación humana, complétala de forma normal o contacta al operador del sitio.
