import { fireEvent, render } from "@testing-library/react";
import { Glider } from "./Glider";

function layout() {
  // jsdom has no layout: item `n` is 50 wide and starts at 50 * n
  const at = (el: HTMLElement) => 50 * Number(el.dataset.n ?? 0);
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(50);
  vi.spyOn(HTMLElement.prototype, "offsetLeft", "get").mockImplementation(function (
    this: HTMLElement,
  ) {
    return at(this);
  });
}
afterEach(() => vi.restoreAllMocks());

test("the block sits behind the chosen item, and is hidden while there is none", () => {
  layout();
  const row = (on: number) => (
    <div>
      <Glider />
      {[0, 1, 2].map((n) => (
        <button key={n} role="tab" data-n={n} aria-selected={n === on} />
      ))}
    </div>
  );
  const { container, rerender } = render(row(0));
  const block = container.querySelector<HTMLElement>(".glider")!;
  expect(block.style.transform).toBe("translate(0px, 0px)");
  rerender(row(2));
  expect(block.style.transform).toBe("translate(100px, 0px)");
  expect(block.style.width).toBe("50px");
  rerender(row(-1));
  expect(block.style.opacity).toBe("0");
  rerender(row(1));
  expect(block.style.opacity).toBe("");
});

test("a second block follows the pointer over the other items, not over the chosen or a blocked one", () => {
  layout();
  const { container } = render(
    <div>
      <Glider />
      <button role="tab" data-n={0} aria-selected />
      <button role="tab" data-n={1} />
      <button data-hov data-n={2} />
      <button role="tab" data-n={3} disabled />
    </div>,
  );
  const block = container.querySelector<HTMLElement>(".glide-over")!;
  const [chosen, tab, row, blocked] = container.querySelectorAll("button");
  expect(block.style.opacity).toBe("0");
  fireEvent.pointerOver(tab);
  expect(block.style.transform).toBe("translate(50px, 0px)");
  fireEvent.pointerOver(row);
  expect(block.style.transform).toBe("translate(100px, 0px)");
  expect(block.style.opacity).toBe("");
  for (const el of [chosen, blocked]) {
    fireEvent.pointerOver(tab);
    fireEvent.pointerOver(el);
    expect(block.style.opacity).toBe("0");
  }
  fireEvent.pointerOver(tab);
  fireEvent.pointerLeave(block.parentElement!);
  expect(block.style.opacity).toBe("0");
});
