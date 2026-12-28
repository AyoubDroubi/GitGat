/**
 * The Latin letter of a key press, for shortcuts; "" for any other key. A
 * layout without Latin letters (Arabic) has the shortcut at the place of the key.
 */
export function letterOf(e: KeyboardEvent): string {
  const typed = e.key.toLowerCase();
  if (/^[a-z]$/.test(typed)) return typed;
  // One character that is not ASCII: a letter of another script.
  return /^[^\x00-\x7f]$/.test(typed) ? (/^Key([A-Z])$/.exec(e.code)?.[1].toLowerCase() ?? "") : "";
}
