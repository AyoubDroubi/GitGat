<script module lang="ts">
  type Key = { keys: string[]; does: string };

  /** Every shortcut of the window. A new one gets its line here. */
  export const KEYS: { where: string; keys: Key[] }[] = [
    {
      where: "Everywhere",
      keys: [
        { keys: ["F1"], does: "These keys" },
        { keys: ["?"], does: "The same, when you are not typing" },
        { keys: ["Ctrl 1", "Ctrl 7"], does: "The screens, in the order of the list on the left" },
        { keys: ["F5"], does: "Read the changes again" },
        { keys: ["Ctrl B"], does: "The list of branches" },
        { keys: ["Ctrl O"], does: "Open a folder" },
        { keys: ["Ctrl K", "Ctrl F"], does: "The filter, in Changes and Assets; the search, in History and Branches" },
        { keys: ["Esc"], does: "Close what is open" },
      ],
    },
    {
      where: "In a list",
      keys: [
        { keys: ["Up", "Down"], does: "The row before, the row after" },
        { keys: ["Page Up", "Page Down"], does: "A page up, a page down" },
        { keys: ["Home", "End"], does: "The first row, the last row" },
        { keys: ["Shift F10"], does: "What you can do with it, the same as a right click" },
        { keys: ["Ctrl C"], does: "Copy the path, the commit id or the branch name" },
        { keys: ["Ctrl Shift C"], does: "Copy the full path" },
      ],
    },
    {
      where: "Changes",
      keys: [
        { keys: ["Space"], does: "Stage or unstage the file" },
        { keys: ["Enter"], does: "Go to the changes of the file, and back with Esc" },
        { keys: ["Left", "Right"], does: "Grouped by folder: close and open the folder" },
        { keys: ["Shift Up", "Shift Down"], does: "Select several files" },
        { keys: ["Ctrl F"], does: "In a diff: find words in it. Enter goes to the next place, Shift Enter back" },
        { keys: ["F7", "Shift F7"], does: "In a diff: the next change, the change before" },
        { keys: ["Ctrl A"], does: "Select all files of the section" },
        { keys: ["Ctrl Enter"], does: "Commit, while you write the message" },
        { keys: ["Tab"], does: "Take the suggested summary, while it is empty" },
        { keys: ["Up"], does: "Your last messages, in an empty summary" },
      ],
    },
    {
      where: "The lines of a changed file",
      keys: [
        { keys: ["Up", "Down"], does: "The block before, the block after" },
        { keys: ["Enter"], does: "Into the lines of the block, and back with Esc" },
        { keys: ["Space"], does: "Choose the line" },
        { keys: ["S"], does: "Stage or unstage the block, or the chosen lines" },
      ],
    },
    {
      where: "History and Branches",
      keys: [
        { keys: ["Enter"], does: "The details of the commit, or switch to the branch" },
        { keys: ["Esc"], does: "One step back, from the changes to the commit" },
        { keys: ["Delete"], does: "Delete the branch or the tag, after a question" },
      ],
    },
    {
      where: "The border between two panes",
      keys: [
        { keys: ["Left", "Right"], does: "Move it" },
        { keys: ["Enter"], does: "The first width again, the same as a double click" },
      ],
    },
  ];

  class Shown {
    open = $state(false);
  }
  export const keysDialog = new Shown();
</script>

<script lang="ts">
  let dialog: HTMLDialogElement | undefined = $state();

  $effect(() => {
    if (!dialog || dialog.open === keysDialog.open) return;
    if (keysDialog.open) {
      if (typeof dialog.showModal === "function") dialog.showModal();
      else dialog.setAttribute("open", "");
    } else if (typeof dialog.close === "function") dialog.close();
    else dialog.removeAttribute("open");
  });
</script>

<dialog bind:this={dialog} aria-labelledby="keys-title" onclose={() => (keysDialog.open = false)}>
  <header>
    <h2 id="keys-title">Keyboard shortcuts</h2>
    <button type="button" onclick={() => (keysDialog.open = false)}>Close</button>
  </header>
  <div class="groups">
    {#each KEYS as group (group.where)}
      <section>
        <h3>{group.where}</h3>
        <dl>
          {#each group.keys as key (key.does)}
            <div>
              <dt>{#each key.keys as k (k)}<kbd>{k}</kbd>{" "}{/each}</dt>
              <dd>{key.does}</dd>
            </div>
          {/each}
        </dl>
      </section>
    {/each}
  </div>
</dialog>

<style>
  dialog {
    width: min(620px, calc(100vw - 48px));
    max-height: calc(100vh - 48px);
    padding: 0;
    overflow: hidden;
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    background: var(--bg-2);
    color: var(--fg-0);
  }
  dialog[open] {
    display: flex;
    flex-direction: column;
  }
  dialog::backdrop {
    background: var(--overlay);
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 18px 20px 12px;
  }
  h2 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--fs-lg);
  }
  header button {
    background: var(--bg-3);
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    padding: 6px 12px;
    color: var(--fg-0);
    font-size: var(--fs-sm);
  }
  header button:hover {
    background: var(--bg-4);
    border-color: var(--line-3);
  }
  .groups {
    overflow-y: auto;
    padding: 0 20px 20px;
  }
  h3 {
    margin: 14px 0 6px;
    font-size: var(--fs-sm);
    color: var(--fg-2);
  }
  dl {
    margin: 0;
  }
  dl div {
    display: grid;
    grid-template-columns: 190px minmax(0, 1fr);
    gap: 12px;
    padding: 5px 0;
    font-size: var(--fs-sm);
    line-height: 1.5;
  }
  dd {
    margin: 0;
  }
  kbd {
    display: inline-block;
    padding: 0 6px;
    border: 1px solid var(--line-2);
    border-radius: var(--r-sm);
    background: var(--bg-3);
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
    white-space: nowrap;
  }
</style>
