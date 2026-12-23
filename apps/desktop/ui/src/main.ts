import "@fontsource/inter/400.css";
import "@fontsource/inter/500.css";
import "@fontsource/inter/600.css";
import "@fontsource/inter/700.css";
import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/500.css";
import "@fontsource/ibm-plex-sans-arabic/400.css";
import "@fontsource/ibm-plex-sans-arabic/600.css";
import "./styles/tokens.css";
import "./styles/base.css";
import { start } from "./lib/start";

const target = document.getElementById("app");
if (!target) throw new Error("#app element missing");

// The cached theme is already on <html> (public/theme-boot.js); the Store
// value is reconciled after mounting.
start(target);
