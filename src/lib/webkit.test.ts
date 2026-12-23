import { expect, it, vi } from "vitest";
import { holdAnimations } from "./webkit";

it("holds a new animation at 0 for one frame and leaves a cancelled one alone", async () => {
  class FakeAnimation {
    timeline = document.timeline;
    currentTime = 30;
    constructor(public playState = "running") {}
    pause = vi.fn(() => (this.playState = "paused"));
    play = vi.fn(() => (this.playState = "running"));
  }
  vi.stubGlobal("CSSAnimation", FakeAnimation);
  vi.stubGlobal("CSSTransition", FakeAnimation);
  const [kept, cancelled, byScript] = [
    new FakeAnimation(),
    new FakeAnimation(),
    { pause: vi.fn() },
  ];
  document.getAnimations = () => [kept, cancelled, byScript] as never;
  let frames: FrameRequestCallback[] = [];
  vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => frames.push(f));
  const frame = () => frames.splice(0).forEach((f) => f(0));

  holdAnimations();
  document.body.append("a page");
  await vi.waitFor(() => expect(frames).toHaveLength(1));
  frame();
  expect(kept).toMatchObject({ playState: "paused", currentTime: 0 });
  expect(byScript.pause).not.toHaveBeenCalled();
  cancelled.playState = "idle";
  frame();
  expect(kept.playState).toBe("running");
  expect(cancelled.play).not.toHaveBeenCalled();

  document.body.append("a change"); // one that is on its way does not start over
  await vi.waitFor(() => expect(frames).toHaveLength(1));
  frame();
  expect(kept.pause).toHaveBeenCalledTimes(1);
  frames = [];
  vi.unstubAllGlobals();
});
