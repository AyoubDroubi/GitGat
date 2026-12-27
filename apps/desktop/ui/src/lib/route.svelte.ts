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
  current = $state<Route>("changes");

  go(route: Route): void {
    this.current = route;
  }
}

export const route = new RouteStore();
