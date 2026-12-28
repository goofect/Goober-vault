import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { host } from "../../host";
import { togglePaused } from "./backdropMotion";
import { LiveBackdrop } from "./LiveBackdrop";

const play = vi.fn(() => Promise.resolve());
const pause = vi.fn();

let close = () => {};
function draw(name: string, show: number) {
  const container = document.body.appendChild(document.createElement("div"));
  const dispose = render(() => <LiveBackdrop name={name} show={show} />, container);
  close = () => { dispose(); container.remove(); close = () => {}; };
  return { container, unmount: () => close() };
}

beforeEach(() => {
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(play);
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(pause);
  vi.spyOn(host, "backdropRead").mockResolvedValue(new ArrayBuffer(1));
  URL.createObjectURL = vi.fn(() => "blob:alpha");
  URL.revokeObjectURL = vi.fn();
});
afterEach(() => {
  close();
  vi.restoreAllMocks();
  play.mockClear();
  pause.mockClear();
});

it("plays a video muted and repeating, and lets the spaces show it", async () => {
  const view = draw("alpha.mp4", 30);
  await vi.waitFor(() => expect(view.container.querySelector("video")).not.toBeNull());
  const video = view.container.querySelector("video")!;
  expect(video.src).toBe("blob:alpha");
  expect(video.loop).toBe(true);
  expect(video.muted).toBe(true);
  expect(play).toHaveBeenCalled();
  expect(document.documentElement.hasAttribute("data-backdrop")).toBe(true);
  expect(document.documentElement.style.getPropertyValue("--backdrop-cover")).toBe("70%");

  view.unmount();
  expect(document.documentElement.hasAttribute("data-backdrop")).toBe(false);
  expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:alpha");
});

it("holds still while paused", async () => {
  const view = draw("alpha.webm", 20);
  await vi.waitFor(() => expect(view.container.querySelector("video")).not.toBeNull());
  expect(togglePaused()).toBe(true);
  expect(pause).toHaveBeenCalled();
  togglePaused();
});

it("draws a still first frame of a moving picture when less motion is asked for", async () => {
  vi.stubGlobal("matchMedia", () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));
  const view = draw("alpha.gif", 20);
  await vi.waitFor(() => expect(view.container.querySelector("canvas")).not.toBeNull());
  expect(view.container.querySelector("img")).toBeNull();
  vi.unstubAllGlobals();
});

it("leaves the spaces solid when the file cannot be read", async () => {
  vi.mocked(host.backdropRead).mockRejectedValue(new Error("gone"));
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  const view = draw("gone.png", 20);
  await vi.waitFor(() => expect(console.error).toHaveBeenCalled());
  expect(view.container.querySelector("img")).toBeNull();
  expect(document.documentElement.hasAttribute("data-backdrop")).toBe(false);
});
