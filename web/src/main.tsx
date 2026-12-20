import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import App from './App';
import { MiniWidget } from './components/MiniWidget';
import './styles.css';

const root = document.getElementById('root');
if (!root) throw new Error('Root element is missing');

const isMini = new URLSearchParams(window.location.search).has('mini');

createRoot(root).render(
  <StrictMode>{isMini ? <MiniWidget /> : <App />}</StrictMode>,
);
