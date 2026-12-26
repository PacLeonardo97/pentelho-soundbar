import "./style.css";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { DiscordActivityPage } from "./pages/activity";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <DiscordActivityPage />
  </StrictMode>,
);
