import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { beforeEach, describe, expect, it } from "vitest";
import { MOCK_PICTURE, MOCK_ROOT, failMock, mockCalls, mockPicture, resetMock } from "../mock";
import { repo } from "../stores/repo.svelte";
import { toasts } from "../stores/toast.svelte";
import type { FileDiff } from "../types";
import DiffView from "./DiffView.svelte";

const PATH = "Content/Textures/T_Stone.png";
const HERE = { state: "here", data: MOCK_PICTURE, size: 1_887_436 } as const;
const diff = (path = PATH): FileDiff => ({ path, kind: { type: "binary", oldSize: 1, newSize: 2, isLfs: true } });
const pictures = (path = PATH) => ({ before: { path, at: "index" }, now: { path, at: "folder" } });

describe("Pictures in the diff", () => {
  beforeEach(async () => {
    resetMock();
    toasts.clear();
    await repo.open(MOCK_ROOT);
    mockPicture("index", PATH, HERE);
    mockPicture("folder", PATH, { ...HERE, size: 2048 });
  });

  it("shows both side by side, with their sizes, or one over the other", async () => {
    const { findByAltText, getByAltText, getByText, getByRole } = render(DiffView, { diff: diff(), pictures: pictures() });
    const before = (await findByAltText("Before")) as HTMLImageElement;
    expect(before.src).toBe(MOCK_PICTURE);
    Object.defineProperty(before, "naturalWidth", { value: 1024 });
    Object.defineProperty(before, "naturalHeight", { value: 512 });
    await fireEvent.load(before);
    expect(getByText("Before · 1024 × 512 · GIF · 1.8 MB")).toBeTruthy();
    expect(getByText("Now · GIF · 2.0 KB")).toBeTruthy();

    await fireEvent.click(getByRole("button", { name: "Overlay" }));
    expect(getByAltText("Now").style.opacity).toBe("0.5");
    await fireEvent.input(getByRole("slider", { name: "From before to now" }), { target: { value: "20" } });
    expect(getByAltText("Now").style.opacity).toBe("0.2");
  });

  it("downloads an older version only when asked", async () => {
    mockPicture("index", PATH, { state: "notHere", size: 1_887_436 });
    const { findByText, findByAltText, getByRole, queryByRole } = render(DiffView, { diff: diff(), pictures: pictures() });
    await findByText("The older version isn’t on this computer.");
    expect(queryByRole("button", { name: "Overlay" })).toBeNull();
    const asked = () => mockCalls.filter((c) => c.command === "fetch_picture").map((c) => c.args);
    expect(asked()).toEqual([]);
    failMock("fetch_picture", { kind: "remote_unavailable", message: "no server" });
    await fireEvent.click(getByRole("button", { name: "Download (1.8 MB)" }));
    await waitFor(() => expect(toasts.items).toHaveLength(1));
    await waitFor(() => expect((getByRole("button", { name: "Download (1.8 MB)" }) as HTMLButtonElement).disabled).toBe(false));
    await fireEvent.click(getByRole("button", { name: "Download (1.8 MB)" }));
    await findByAltText("Before");
    expect(asked()).toEqual([{ path: PATH, at: "index" }, { path: PATH, at: "index" }]);
  });

  it("says what there is instead of a picture", async () => {
    mockPicture("index", PATH, { state: "none" });
    mockPicture("folder", PATH, { state: "tooLarge", size: 30 * 1024 * 1024 });
    const { findByText } = render(DiffView, { diff: diff(), pictures: pictures() });
    await findByText("The picture is new.");
    await findByText("30.0 MB: too large to show here.");
  });

  it("asks nothing for a file that is no picture", async () => {
    const path = "Content/Maps/L_HeroLevel.umap";
    const { getByText } = render(DiffView, { diff: diff(path), pictures: pictures(path) });
    expect(getByText("Binary file")).toBeTruthy();
    expect(mockCalls.some((c) => c.command === "read_picture")).toBe(false);
  });
});
