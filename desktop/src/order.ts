/** Move `block` as one group so it sits immediately before `before`, or at the end. */
export function reorder(order: number[], block: number[], before: number | null): number[] {
  const selected = new Set(block);
  const moving = order.filter((id) => selected.has(id));
  if (moving.length === 0 || (before !== null && selected.has(before))) return order.slice();
  const rest = order.filter((id) => !selected.has(id));
  const index = before === null ? rest.length : rest.indexOf(before);
  if (index < 0) return order.slice();
  return [...rest.slice(0, index), ...moving, ...rest.slice(index)];
}

/** Slide the selected group one slot up or down. Non-contiguous picks travel together. */
export function nudge(order: number[], block: number[], direction: -1 | 1): number[] {
  const selected = new Set(block);
  const moving = order.filter((id) => selected.has(id));
  if (moving.length === 0 || moving.length === order.length) return order.slice();
  const first = order.indexOf(moving[0]);
  const parked = order.slice(0, first).filter((id) => !selected.has(id)).length;
  const target = parked + direction;
  const rest = order.filter((id) => !selected.has(id));
  if (target < 0 || target > rest.length) return order.slice();
  return [...rest.slice(0, target), ...moving, ...rest.slice(target)];
}
