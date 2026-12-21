import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import '@fontsource-variable/atkinson-hyperlegible-next/wght.css'
import '@fontsource-variable/atkinson-hyperlegible-next/wght-italic.css'
import '@fontsource-variable/source-serif-4/wght.css'
import './styles.css'
import './mobile.css'
import App from './App'
import { applySettings, cachedSettings } from './i18n'

// Before the first paint: this device's last settings, so the page doesn't flash.
applySettings(cachedSettings())

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
)
