export type Route = "changes" | "history" | "branches" | "assets" | "repositories" | "settings";

export const routes: readonly Route[] = [
  "changes",
  "history",
  "branches",
  "assets",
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
