import { mount } from "svelte";
import App from "../App.svelte";
import { theme } from "./theme.svelte";

/**
 * Mounts the app at once (theme-boot.js already applied the cached theme)
 * and reconciles the theme with the Store in the background, so a slow or
 * hung `get_setting` never holds the window empty.
 */
export function start(target: HTMLElement): ReturnType<typeof mount> {
  const app = mount(App, { target });
  void theme.init();
  return app;
}
