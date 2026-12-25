<script module lang="ts">
  /** The text dialog: a note or text box being written. */
  export interface NoteEdit {
    /** An existing annotation. */
    a?: import("./api").AnnotView;
    /** One to add where the page was clicked. */
    create?: { kind: "note" | "freetext"; page: number; rect: number[] };
    /** A comment on selected text: a highlight with the comment as its contents. */
    marks?: { page: number; rects: number[][] }[];
    text: string;
  }
</script>

<script lang="ts">
  // The shell's small questions, each a modal card: a password, unsaved
  // work kept after a crash, replacing a converted form's original, a
  // form's scripts and what they say, a note's text, and unsaved changes.
  import { tick } from "svelte";
  import { lang, t } from "./i18n.svelte";
  import { modal } from "./modals";
  import { nameOf, type Tab } from "./tabs";

  interface Props {
    /** A protected file's password asked for: to open `path` (null: the launch file), or for `then`. */
    pwPrompt: { path: string | null; wrong: boolean; then?: (pw: string) => void } | null;
    initialPath: string | null;
    onsubmitPw: (pw: string) => void;
    oncancelPw: () => void;
    restoreOffer: { tabId: number; name: string; when: number } | null;
    onanswerRestore: (keep: boolean) => void;
    xfaReplace: { name: string; resolve: (yes: boolean) => void } | null;
    onanswerXfa: (yes: boolean) => void;
    scriptAsk: { tabId: number; name: string } | null;
    onanswerScripts: (yes: boolean) => void;
    scriptAlerts: string[];
    ondismissAlert: () => void;
    noteEdit: NoteEdit | null;
    onsaveNote: () => void;
    unsavedPrompt: { tab: Tab; resolve: (r: "save" | "discard" | "cancel") => void } | null;
    onanswerUnsaved: (r: "save" | "discard" | "cancel") => void;
  }
  let {
    pwPrompt,
    initialPath,
    onsubmitPw,
    oncancelPw,
    restoreOffer,
    onanswerRestore,
    xfaReplace,
    onanswerXfa,
    scriptAsk,
    onanswerScripts,
    scriptAlerts,
    ondismissAlert,
    noteEdit = $bindable(),
    onsaveNote,
    unsavedPrompt,
    onanswerUnsaved,
  }: Props = $props();

  let password = $state("");
  let pwField: HTMLInputElement | null = $state(null);
  // Each new ask (a wrong password asks again) starts empty, with the caret in the field.
  $effect(() => {
    if (!pwPrompt) return;
    password = "";
    void tick().then(() => pwField?.focus());
  });

  function submit(e: SubmitEvent) {
    e.preventDefault();
    const pw = password;
    password = "";
    onsubmitPw(pw);
  }
</script>

{#if pwPrompt}
  <div class="overlay" use:modal>
    <form class="password" aria-labelledby="pw-title" onsubmit={submit}>
      <h2 id="pw-title">{t("pw.title")}</h2>
      <p dir="auto">
        {t("pw.protected", { name: pwPrompt.path ? nameOf(pwPrompt.path) : nameOf(initialPath ?? "") })}
      </p>
      <label>
        {t("pw.password")}
        <input
          type="password"
          bind:this={pwField}
          bind:value={password}
          autocomplete="off"
          onkeydown={(e) => e.key === "Escape" && oncancelPw()}
        />
      </label>
      {#if pwPrompt.wrong}<p class="error" role="alert">{t("pw.wrong")}</p>{/if}
      <div class="actions">
        <button type="submit" class="primary">{t("pw.open")}</button>
        <button type="button" onclick={oncancelPw}>{t("common.cancel")}</button>
      </div>
    </form>
  </div>
{/if}
{#if restoreOffer}
  <div class="overlay" use:modal>
    <div class="password" role="alertdialog" aria-modal="true" aria-labelledby="restore-title">
      <h2 id="restore-title" dir="auto">{t("restore.title", { name: restoreOffer.name })}</h2>
      <p>{t("restore.body", { when: new Date(restoreOffer.when).toLocaleString(lang()) })}</p>
      <div class="actions">
        <!-- svelte-ignore a11y_autofocus -->
        <button class="primary" autofocus onclick={() => onanswerRestore(true)}>
          {t("restore.keep")}
        </button>
        <button onclick={() => onanswerRestore(false)}>{t("restore.discard")}</button>
      </div>
    </div>
  </div>
{/if}
{#if xfaReplace}
  {@const ask = xfaReplace}
  <div class="overlay" use:modal>
    <div class="password" role="alertdialog" aria-modal="true" aria-labelledby="xfa-title">
      <h2 id="xfa-title" dir="auto">{t("xfa.replaceTitle")}</h2>
      <p dir="auto">{t("xfa.replaceBody", { name: ask.name })}</p>
      <div class="actions">
        <button class="xfa-replace" onclick={() => onanswerXfa(true)}>
          {t("xfa.replace")}
        </button>
        <!-- svelte-ignore a11y_autofocus -->
        <button class="primary xfa-cancel" autofocus onclick={() => onanswerXfa(false)}>
          {t("xfa.cancel")}
        </button>
      </div>
    </div>
  </div>
{/if}
{#if scriptAsk}
  {@const ask = scriptAsk}
  <div class="overlay" use:modal>
    <div class="password" role="alertdialog" aria-modal="true" aria-labelledby="scripts-title">
      <h2 id="scripts-title" dir="auto">{t("scripts.askTitle")}</h2>
      <p dir="auto">{t("scripts.ask", { name: ask.name })}</p>
      <div class="actions">
        <!-- svelte-ignore a11y_autofocus -->
        <button class="primary scripts-run" autofocus onclick={() => onanswerScripts(true)}>
          {t("scripts.run")}
        </button>
        <button class="scripts-dont" onclick={() => onanswerScripts(false)}>
          {t("scripts.dontRun")}
        </button>
      </div>
    </div>
  </div>
{:else if scriptAlerts.length}
  <div class="overlay" use:modal>
    <div class="password script-alert" role="alertdialog" aria-modal="true" aria-labelledby="alert-title">
      <h2 id="alert-title" dir="auto">{t("scripts.alertTitle")}</h2>
      <p dir="auto" class="alert-text">{scriptAlerts[0]}</p>
      <div class="actions">
        <!-- svelte-ignore a11y_autofocus -->
        <button class="primary" autofocus onclick={ondismissAlert}>
          {t("scripts.ok")}
        </button>
      </div>
    </div>
  </div>
{/if}
{#if noteEdit}
  <div class="overlay" use:modal>
    <form
      class="password"
      onsubmit={(e) => {
        e.preventDefault();
        onsaveNote();
      }}
    >
      <label>
        {noteEdit.marks
          ? t("selbar.commentTitle")
          : noteEdit.create?.kind === "freetext" || noteEdit.a?.kind === "freetext"
            ? t("ctx.textTitle")
            : t("ctx.noteTitle")}
        <!-- svelte-ignore a11y_autofocus -->
        <textarea
          rows="5"
          dir="auto"
          autofocus
          bind:value={noteEdit.text}
          onkeydown={(e) => {
            if (e.key === "Escape") noteEdit = null;
            if (e.key === "Enter" && e.ctrlKey) onsaveNote();
          }}></textarea>
      </label>
      <div class="actions">
        <button type="submit" class="primary">{t("ctx.noteSave")}</button>
        <button type="button" onclick={() => (noteEdit = null)}>{t("common.cancel")}</button>
      </div>
    </form>
  </div>
{/if}
{#if unsavedPrompt}
  <div class="overlay" use:modal>
    <div class="password" role="alertdialog" aria-modal="true" aria-labelledby="unsaved-title">
      <h2 id="unsaved-title" dir="auto">{t("unsaved.title", { name: unsavedPrompt.tab.name })}</h2>
      <p>{t("unsaved.body")}</p>
      <div class="actions">
        <!-- svelte-ignore a11y_autofocus -->
        <button class="primary" autofocus onclick={() => onanswerUnsaved("save")}>
          {t("unsaved.save")}
        </button>
        <button onclick={() => onanswerUnsaved("discard")}>{t("unsaved.discard")}</button>
        <button onclick={() => onanswerUnsaved("cancel")}>{t("common.cancel")}</button>
      </div>
    </div>
  </div>
{/if}

<style>
  /* The same skeleton as Dialog.svelte: title, text, then the actions with
     one primary button. */
  .overlay {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    background: var(--overlay);
    z-index: 10;
  }
  .password {
    display: grid;
    gap: 12px;
    width: min(440px, 92vw);
    padding: 24px;
    background: var(--raised);
    border: 0;
    border-radius: var(--r-panel);
    box-shadow:
      0 0 0 1px var(--edge),
      0 24px 60px var(--popup-shadow);
    color: var(--text);
  }
  .password h2 {
    margin: 0 0 4px;
    font-size: 16px;
    font-weight: 700;
  }
  .password p {
    margin: 0;
    color: var(--text-2);
  }
  .password label {
    display: grid;
    gap: 4px;
  }
  .actions {
    display: flex;
    gap: 8px;
    justify-content: flex-end;
    padding-top: 8px;
  }
  .actions button {
    min-height: 32px;
    padding: 4px 14px;
  }
  .actions button.primary {
    padding: 4px 16px;
  }
  .error {
    color: var(--error);
  }
  textarea {
    width: 100%;
    padding: 8px;
    resize: vertical;
  }
</style>
