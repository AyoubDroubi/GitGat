import "@fontsource-variable/space-grotesk";
import "@fontsource-variable/bricolage-grotesque";
import "@fontsource-variable/jetbrains-mono";
import "@fontsource/ibm-plex-sans-arabic/400.css";
import "@fontsource/ibm-plex-sans-arabic/600.css";
import "./styles/tokens.css";
import "./styles/base.css";
import "./styles/menu.css";
import { start } from "./lib/start";

const target = document.getElementById("app");
if (!target) throw new Error("#app element missing");

// The cached theme is already on <html> (public/theme-boot.js); the Store
// value is reconciled after mounting.
start(target);
