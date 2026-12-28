import React, { useState } from 'react';
import { IoClose, IoTrash, IoInformationCircle } from 'react-icons/io5';
import './SettingsModal.css';

function SettingsModal({ onClose }) {
  const [clearing, setClearing] = useState(false);

  const handleClearAll = async () => {
    if (window.confirm('¿Estás seguro de que quieres eliminar todos los datos de navegación? Esto incluye cookies, cache, y cerrarás sesión en todos los sitios.')) {
      if (window.browserAPI) {
        setClearing(true);
        try {
          await window.browserAPI.clearBrowsingData();
          alert('Todos los datos han sido eliminados');
        } finally {
          setClearing(false);
        }
      }
    }
  };

  const handleClearCookies = async () => {
    if (!window.browserAPI) return;
    setClearing(true);
    try {
      await window.browserAPI.clearCookies();
      alert('Cookies eliminadas. Puede que necesites volver a iniciar sesión.');
    } finally {
      setClearing(false);
    }
  };

  return (
    <div className="settings-modal-overlay" onClick={onClose}>
      <div className="settings-modal" onClick={(e) => e.stopPropagation()}>
        <div className="settings-header">
          <h2>Configuración</h2>
          <button className="close-settings" onClick={onClose}>
            <IoClose />
          </button>
        </div>

        <div className="settings-content">
          <section className="settings-section">
            <h3>Privacidad y Datos</h3>
            
            <div className="settings-item">
              <div className="settings-item-info">
                <IoInformationCircle className="info-icon" />
                <div>
                  <div className="settings-item-title">Datos del navegador</div>
                  <div className="settings-item-description">
                    Tauri limpia el cache y el almacenamiento local junto con las cookies.
                  </div>
                </div>
              </div>
              <button 
                className="settings-button" 
                onClick={handleClearAll}
                disabled={clearing}
              >
                <IoTrash /> Limpiar datos
              </button>
            </div>

            <div className="settings-item">
              <div className="settings-item-info">
                <IoInformationCircle className="info-icon" />
                <div>
                  <div className="settings-item-title">Cookies</div>
                  <div className="settings-item-description">
                    Elimina las cookies HTTP del perfil compartido del navegador.
                  </div>
                </div>
              </div>
              <button 
                className="settings-button" 
                onClick={handleClearCookies}
                disabled={clearing}
              >
                <IoTrash /> Eliminar Cookies
              </button>
            </div>

          </section>

          <section className="settings-section">
            <h3>Información</h3>
            <div className="settings-info">
            <p><strong>Navegador BrowAI</strong></p>
              <p>Versión 2.0.0 · Tauri + React</p>
              <p className="settings-note">
                Este navegador guarda automáticamente cookies y cache para mantener tus sesiones activas.
                Los marcadores e historial se guardan localmente en tu dispositivo.
              </p>
            </div>
          </section>
        </div>
      </div>
    </div>
  );
}

export default SettingsModal;
