import { render } from "@testing-library/svelte";
import { beforeEach, expect, it } from "vitest";
import { MOCK_ROOT, resetMock } from "../mock";
import { repo } from "../stores/repo.svelte";
import Rail from "./Rail.svelte";

beforeEach(async () => {
  resetMock();
  await repo.open(MOCK_ROOT);
});

const card = (c: HTMLElement) => c.querySelector<HTMLElement>(".repo-card")!;

it("shows the host of the remote, with the full folder in the title", () => {
  const { container } = render(Rail);
  expect(card(container).textContent).toContain("dev.azure.com · shafaq");
  expect(card(container).title).toBe(MOCK_ROOT);
});

it("shows where the repository is when its remote is a folder or there is none", () => {
  const root = "D:\\Work\\Trials\\July\\game";
  for (const remote of ["file:///D:/Trials/remote.git", null]) {
    repo.summary = { ...repo.summary!, root, remote };
    const { container, unmount } = render(Rail);
    expect(container.querySelector(".repo-host")?.textContent).toBe("D:\\…\\July");
    expect(card(container).title).toBe(root);
    unmount();
  }
});
