import '@fontsource-variable/atkinson-hyperlegible-next/index.css';
import '@fontsource-variable/noto-sans-tamil/index.css';
import '@fontsource-variable/stix-two-text/index.css';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './styles/base.css';
import './styles/shell.css';
import './styles/item.css';
import './styles/pages.css';
import './styles/admin.css';
import './styles/touch.css';
import './lib/theme';
import { App } from './app';
import { LangProvider } from './lib/i18n';

createRoot(document.getElementById('root')!).render(<StrictMode><LangProvider><App /></LangProvider></StrictMode>);
if (import.meta.env.PROD && 'serviceWorker' in navigator) window.addEventListener('load', () => void navigator.serviceWorker.register('/sw.js').catch(() => {}));
