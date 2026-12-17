function overflowOf(el: Element, axis: "x" | "y"): string {
  const style = getComputedStyle(el);
  return axis === "x" ? style.overflowX : style.overflowY;
}

function scrollsOn(el: Element, axis: "x" | "y"): boolean {
  const overflow = overflowOf(el, axis);
  if (overflow !== "auto" && overflow !== "scroll") return false;
  return axis === "x" ? el.scrollWidth > el.clientWidth : el.scrollHeight > el.clientHeight;
}

export function inHorizontalScroller(target: EventTarget | null): boolean {
  for (let el = target instanceof Element ? target : null; el && el !== document.documentElement; el = el.parentElement) {
    if (scrollsOn(el, "x")) return true;
  }
  return false;
}

export function inScrolledVertically(target: EventTarget | null, root: Element): boolean {
  for (let el = target instanceof Element ? target : null; el && el !== root; el = el.parentElement) {
    if (scrollsOn(el, "y") && el.scrollTop > 0) return true;
  }
  return false;
}

export function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.isContentEditable || target.closest("input, textarea, select, [contenteditable='true'], [role='textbox']") !== null;
}
