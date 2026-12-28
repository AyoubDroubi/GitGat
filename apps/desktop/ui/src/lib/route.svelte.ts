import { view } from "./view.svelte";

export type Route = "changes" | "history" | "branches" | "assets" | "files" | "repositories" | "settings";

export const routes: readonly Route[] = [
  "changes",
  "history",
  "branches",
  "assets",
  "files",
  "repositories",
  "settings",
];

class RouteStore {
  current = $state<Route>(routes.find((r) => r === view.screen) ?? "changes");

  go(route: Route): void {
    this.current = route;
    view.screen = route;
  }
}

export const route = new RouteStore();
