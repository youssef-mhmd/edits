<script lang="ts">
  // Sign with a certificate (.pfx / .p12) dialog (M18).
  import { open as openFile } from "@tauri-apps/plugin-dialog";
  import Dialog from "./Dialog.svelte";
  import type { SignCertRequest } from "./api";
  import { t } from "./i18n.svelte";

  export interface CertDraft {
    certPath: string;
    password: string;
    mode: "field" | "box" | "invisible";
    field: string;
    page: number | null;
    rect: [number, number, number, number] | null;
    picture: string | null;
    reason: string;
    location: string;
  }

  interface Props {
    draft: CertDraft;
    /** Unsigned, non-read-only signature field names in this document. */
    fields: string[];
    /** Saved signature pictures from signatures.json (PNG data URLs). */
    pictures: string[];
    /** Pause the dialog so the user can drag a box on a page. */
    ondraw: (draft: CertDraft) => void;
    /** Sign and save; resolves with an error message, or null. */
    onapply: (req: SignCertRequest) => Promise<string | null>;
    onclose: () => void;
  }

  let { draft, fields, pictures, ondraw, onapply, onclose }: Props = $props();

  // svelte-ignore state_referenced_locally
  let certPath = $state(draft.certPath);
  // svelte-ignore state_referenced_locally
  let password = $state(draft.password);
  // svelte-ignore state_referenced_locally
  let mode: "field" | "box" | "invisible" = $state(draft.mode);
  // svelte-ignore state_referenced_locally
  let field = $state(draft.field || fields[0] || "");
  // svelte-ignore state_referenced_locally
  let picture: string | null = $state(draft.picture);
  // svelte-ignore state_referenced_locally
  let reason = $state(draft.reason);
  // svelte-ignore state_referenced_locally
  let location = $state(draft.location);
  let showPw = $state(false);
  let busy = $state(false);
  let error = $state("");

  const boxReady = $derived(draft.page !== null && draft.rect !== null);
  const canOk = $derived(
    certPath.trim().length > 0 &&
      (mode === "invisible" || (mode === "field" && field.length > 0) || (mode === "box" && boxReady)),
  );

  function currentDraft(): CertDraft {
    return {
      certPath,
      password,
      mode,
      field,
      page: draft.page,
      rect: draft.rect,
      picture,
      reason,
      location,
    };
  }

  async function browse() {
    const picked = await openFile({
      title: t("csig.pickCert"),
      filters: [{ name: "PKCS #12", extensions: ["pfx", "p12"] }],
    });
    if (typeof picked === "string") certPath = picked;
  }

  async function ok() {
    busy = true;
    error = "";
    const req: SignCertRequest = {
      cert_path: certPath.trim(),
      password,
      field: mode === "field" ? field : null,
      page: mode === "box" ? draft.page : null,
      rect: mode === "box" ? draft.rect : null,
      reason: reason.trim() || null,
      location: location.trim() || null,
      graphic_data: mode !== "invisible" ? picture : null,
    };
    const e = await onapply(req);
    busy = false;
    if (e) error = e;
    else onclose();
  }
</script>

<Dialog
  title={t("csig.title")}
  ok={t("csig.ok")}
  {canOk}
  {busy}
  {error}
  onok={() => void ok()}
  oncancel={onclose}
>
  <div class="row">
    <label for="sig-cert-path">{t("csig.certFile")}</label>
    <div class="file-pick">
      <input id="sig-cert-path" type="text" bind:value={certPath} dir="ltr" />
      <button type="button" onclick={() => void browse()}>{t("csig.browse")}</button>
    </div>
  </div>

  <div class="row">
    <label for="sig-cert-pw">{t("csig.password")}</label>
    <input id="sig-cert-pw" type={showPw ? "text" : "password"} bind:value={password} autocomplete="off" />
  </div>
  <label><input type="checkbox" bind:checked={showPw} />{t("prot.show")}</label>

  <fieldset>
    <legend>{t("csig.placement")}</legend>
    {#if fields.length}
      <label class="inline">
        <input type="radio" bind:group={mode} value="field" />
        <span>{t("csig.placeField")}</span>
        <select bind:value={field} disabled={mode !== "field"}>
          {#each fields as name (name)}
            <option value={name}>{name}</option>
          {/each}
        </select>
      </label>
    {/if}
    <div class="box-row">
      <label>
        <input type="radio" bind:group={mode} value="box" />
        <span>{t("csig.placeBox")}</span>
      </label>
      {#if mode === "box"}
        <div class="box-pick">
          {#if boxReady && draft.page !== null}
            <span class="picked">{t("csig.boxPicked", { n: draft.page + 1 })}</span>
          {/if}
          <button type="button" onclick={() => ondraw({ ...currentDraft(), mode: "box" })}>
            {t(boxReady ? "csig.redrawBox" : "csig.drawBox")}
          </button>
        </div>
      {/if}
    </div>
    <label>
      <input type="radio" bind:group={mode} value="invisible" />
      <span>{t("csig.placeInvisible")}</span>
    </label>
  </fieldset>

  {#if mode !== "invisible" && pictures.length}
    <fieldset>
      <legend>{t("csig.picture")}</legend>
      <div class="pics">
        <button type="button" class="pic" class:chosen={picture === null} onclick={() => (picture = null)}>
          {t("csig.pictureNone")}
        </button>
        {#each pictures as png, i (png)}
          <button
            type="button"
            class="pic img"
            class:chosen={picture === png}
            aria-label={t("csig.picture") + " " + (i + 1)}
            onclick={() => (picture = png)}
          >
            <img src={png} alt="" />
          </button>
        {/each}
      </div>
    </fieldset>
  {/if}

  <div class="row">
    <label for="sig-reason">{t("csig.reasonLabel")}</label>
    <input id="sig-reason" type="text" bind:value={reason} dir="auto" />
  </div>
  <div class="row">
    <label for="sig-location">{t("csig.locationLabel")}</label>
    <input id="sig-location" type="text" bind:value={location} dir="auto" />
  </div>

  <p class="note">{t("csig.note")}</p>
</Dialog>

<style>
  .row {
    display: grid;
    gap: 4px;
  }
  .row input,
  select {
    background: var(--control);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    padding: 4px 8px;
    font: inherit;
    min-width: 0;
  }
  select:hover:not(:disabled) {
    border-color: var(--accent);
  }
  .file-pick {
    display: flex;
    gap: 6px;
  }
  .file-pick input {
    flex: 1;
  }
  .file-pick button,
  .box-pick button {
    padding: 4px 10px;
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    background: var(--control);
    color: var(--text);
    font: inherit;
    cursor: pointer;
    white-space: nowrap;
  }
  .file-pick button:hover,
  .box-pick button:hover {
    background: var(--control-hover);
  }
  .inline {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .inline select {
    flex: 1;
  }
  .box-row {
    display: grid;
    gap: 6px;
  }
  .box-pick {
    display: flex;
    align-items: center;
    gap: 8px;
    padding-inline-start: 22px;
  }
  .picked {
    color: var(--muted);
    font-size: 12px;
  }
  .pics {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .pic {
    padding: 4px 8px;
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    background: var(--control);
    color: var(--text);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .pic:hover {
    background: var(--control-hover);
  }
  .pic.img {
    padding: 3px 6px;
    background: var(--raised);
  }
  .pic.img img {
    display: block;
    height: 28px;
    max-width: 96px;
    object-fit: contain;
  }
  .pic.chosen {
    border-color: var(--accent);
    box-shadow: 0 0 0 1px var(--accent);
  }
</style>
