import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>
      <div className="flex h-full items-center justify-center text-sm text-neutral-500">
        NoteFork
      </div>
    </StrictMode>,
  );
}
