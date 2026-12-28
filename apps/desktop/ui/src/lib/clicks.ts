/**
 * For a button whose row or message leaves at once: another one is under the
 * pointer by the second click of a double click, and that one was not meant.
 */
export function firstClick(run: () => void): (e: MouseEvent) => void {
  return (e) => {
    if (e.detail <= 1) run();
  };
}
