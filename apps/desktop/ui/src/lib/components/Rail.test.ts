import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, expect, it } from "vitest";
import { closeMenu } from "../menu";
import { MOCK_ROOT, holdMock, mockCalls, resetMock } from "../mock";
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

it("says that a repository is opening instead of that there is none", async () => {
  repo.close();
  const release = holdMock("open_repo");
  const { container } = render(Rail);
  const opened = repo.open(MOCK_ROOT);
  await tick();
  expect(card(container).textContent).toContain("Opening your repository…");
  expect(card(container).textContent).not.toContain("No repository");
  release();
  await opened;
  await tick();
  expect(card(container).textContent).not.toContain("Opening");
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

afterEach(() => closeMenu(false));

it("the repository opens in Explorer and in a terminal from its menu", async () => {
  const { container } = render(Rail);
  const items = () => [...document.querySelectorAll<HTMLElement>(".ctx .ctx-item")];
  await fireEvent.contextMenu(card(container));
  expect(items().map((e) => e.textContent)).toEqual(["Show in Explorer", "Open in terminal", "Copy full path"]);
  await fireEvent.click(items()[1]);
  await fireEvent.contextMenu(card(container));
  await fireEvent.click(items()[0]);
  const sent = () => mockCalls.filter((c) => /terminal|explorer/.test(c.command)).map((c) => [c.command, c.args]);
  await waitFor(() =>
    expect(sent()).toEqual([
      ["open_terminal", {}],
      ["show_in_explorer", { path: null }],
    ]),
  );
});

it("has no menu while no repository is open", async () => {
  repo.close();
  const { container } = render(Rail);
  await fireEvent.contextMenu(card(container));
  expect(document.querySelector(".ctx")).toBeNull();
});

it("the card opens the last repositories, with the open one marked", async () => {
  const { container } = render(Rail);
  await repo.loadRecents();
  await fireEvent.click(card(container));
  const items = () => [...document.querySelectorAll<HTMLElement>(".ctx .ctx-item")];
  expect(items().map((e) => e.querySelector("bdi")?.textContent)).toEqual([
    "ShafaqGame",
    "ShafaqTools",
    "Open folder…",
    "All repositories",
  ]);
  expect(items()[0].getAttribute("aria-checked")).toBe("true");
  await fireEvent.click(items()[1]);
  await waitFor(() => expect(repo.summary?.name).toBe("ShafaqTools"));
});
