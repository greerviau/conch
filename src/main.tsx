import React from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { RecordingIndicator } from "./RecordingIndicator";
import { Widget } from "./Widget";
import "./style.css";
const surface = new URLSearchParams(window.location.search);
const overlay = surface.has("overlay");
if (overlay) {
  document.documentElement.classList.add("overlay-surface");
  document.body.classList.add("overlay-surface");
}
createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    {overlay ? (
      <RecordingIndicator />
    ) : surface.has("widget") ? (
      <Widget />
    ) : (
      <App />
    )}
  </React.StrictMode>,
);
