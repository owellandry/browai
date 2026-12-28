import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App';
import { installBrowserApi } from './api/browser';
import './index.css';

installBrowserApi();

ReactDOM.createRoot(document.getElementById('root')).render(<App />);
