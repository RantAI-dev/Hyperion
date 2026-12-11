import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider } from "@tanstack/react-router";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { queryClient, router } from "./app/router";
import { ToastProvider } from "./components/Toast";
import "./styles/tokens.css";
import "./styles/base.css";
import "./styles/components.css";
import "./styles/editors.css";
import "./styles/traces.css";
import "./styles/library.css";
import "./styles/playground.css";
import "./styles/guard.css";
import "./styles/settings.css";
import "./styles/connect.css";
import "./styles/redteam.css";
import "./styles/monitors.css";

try {
  const theme = localStorage.getItem("hyperion.theme");
  if (theme === "light" || theme === "dark") document.documentElement.dataset.theme = theme;
} catch {
  // No storage: follow the system theme.
}

const container = document.getElementById("root");
if (container) {
  createRoot(container).render(
    <StrictMode>
      <QueryClientProvider client={queryClient}>
        <ToastProvider>
          <RouterProvider router={router} />
        </ToastProvider>
      </QueryClientProvider>
    </StrictMode>,
  );
}
