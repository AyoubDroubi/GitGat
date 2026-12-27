/** Opens or closes a modal dialog. jsdom knows neither, so there it is an attribute. */
export function setOpen(dialog: HTMLDialogElement | undefined, open: boolean): void {
  if (!dialog || dialog.open === open) return;
  if (open) {
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
  } else if (typeof dialog.close === "function") dialog.close();
  else dialog.removeAttribute("open");
}
