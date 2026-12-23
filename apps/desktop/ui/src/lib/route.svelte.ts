export type Route = "changes" | "history" | "branches" | "locks" | "repositories";

export const routes: readonly Route[] = [
  "changes",
  "history",
  "branches",
  "locks",
  "repositories",
];

class RouteStore {
  current = $state<Route>("changes");

  go(route: Route): void {
    this.current = route;
  }
}

export const route = new RouteStore();
