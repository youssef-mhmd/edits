<script lang="ts">
  // Protect a document: a password to open it, and permissions with a
  // password that lifts them. Or take protection away. Either saves the
  // file written anew.
  import Dialog from "./Dialog.svelte";
  import type { Permissions, Protection, SecurityInfo } from "./api";
  import { t } from "./i18n.svelte";

  interface Props {
    info: SecurityInfo;
    /** True when the document holds certificate signatures that rewriting will break (M18). */
    signed?: boolean;
    /** Saves with the protection; rejects with what went wrong. */
    onapply: (p: Protection, allowBreakSignatures: boolean) => Promise<void>;
    onclose: () => void;
  }
  let { info, signed = false, onapply, onclose }: Props = $props();

  const PERMS: [keyof Permissions, string][] = [
    ["print", "prot.print"],
    ["print_high", "prot.printHigh"],
    ["copy", "prot.copy"],
    ["modify", "prot.modify"],
    ["annotate", "prot.annotate"],
    ["fill", "prot.fill"],
    ["assemble", "prot.assemble"],
  ];

  // svelte-ignore state_referenced_locally
  const start = info;
  let open = $state(!start.encrypted || start.password);
  let user = $state("");
  let user2 = $state("");
  let restrict = $state(start.encrypted && Object.values(start.permissions).some((v) => !v));
  let owner = $state("");
  let owner2 = $state("");
  let perms: Permissions = $state({ ...start.permissions });
  let show = $state(false);

  const problem = $derived.by(() => {
    if (!open && !restrict) return t("prot.needOne");
    if (open && !user) return t("prot.needUser");
    if (open && user !== user2) return t("prot.mismatch");
    if (restrict && !owner) return t("prot.needOwner");
    if (restrict && owner !== owner2) return t("prot.mismatch");
    if (open && restrict && owner === user) return t("prot.same");
    return "";
  });

  function ok(breakOk: boolean) {
    const all: Permissions = {
      print: true,
      print_high: true,
      modify: true,
      copy: true,
      annotate: true,
      fill: true,
      assemble: true,
    };
    return onapply(
      {
        kind: "set",
        user: open ? user : "",
        // Without restrictions the open password also lifts them.
        owner: restrict ? owner : user,
        permissions: restrict ? { ...perms, print_high: perms.print && perms.print_high } : all,
      },
      breakOk,
    );
  }
</script>

<Dialog
  title={t("prot.title")}
  ok={start.encrypted ? t("prot.change") : t("prot.ok")}
  canOk={!problem}
  {signed}
  error={user || owner ? problem : ""}
  onok={ok}
  oncancel={onclose}
>
  {#if start.encrypted}
    <p class="note state" role="status">
      {start.password
        ? t("prot.nowPassword", { method: start.method })
        : t("prot.nowPerms", { method: start.method })}
    </p>
  {/if}
  <label><input type="checkbox" bind:checked={open} />{t("prot.open")}</label>
  {#if open}
    <div class="pw">
      <label>
        <span>{t("prot.password")}</span>
        <input type={show ? "text" : "password"} bind:value={user} autocomplete="new-password" />
      </label>
      <label>
        <span>{t("prot.again")}</span>
        <input
          type={show ? "text" : "password"}
          bind:value={user2}
          autocomplete="new-password"
          aria-invalid={!!user2 && user !== user2}
        />
      </label>
    </div>
  {/if}
  <label><input type="checkbox" bind:checked={restrict} />{t("prot.restrict")}</label>
  {#if restrict}
    <div class="pw">
      <label>
        <span>{t("prot.ownerPassword")}</span>
        <input type={show ? "text" : "password"} bind:value={owner} autocomplete="new-password" />
      </label>
      <label>
        <span>{t("prot.again")}</span>
        <input
          type={show ? "text" : "password"}
          bind:value={owner2}
          autocomplete="new-password"
          aria-invalid={!!owner2 && owner !== owner2}
        />
      </label>
    </div>
    <fieldset class="perms">
      <legend>{t("prot.allow")}</legend>
      {#each PERMS as [k, label] (k)}
        <label>
          <input type="checkbox" bind:checked={perms[k]} disabled={k === "print_high" && !perms.print} />
          {t(label as "prot.print")}
        </label>
      {/each}
    </fieldset>
    <p class="note">{t("prot.permsNote")}</p>
  {/if}
  <label><input type="checkbox" bind:checked={show} />{t("prot.show")}</label>
  <p class="note">{t("prot.note")}</p>
  {#snippet extra({ busy, breakOk, run })}
    {#if start.encrypted}
      <button
        type="button"
        disabled={busy || !breakOk}
        onclick={() => void run(() => onapply({ kind: "remove" }, breakOk))}
      >
        {t("prot.remove")}
      </button>
    {/if}
  {/snippet}
</Dialog>

<style>
  .pw {
    display: grid;
    gap: 8px;
    padding-inline-start: 24px;
  }
  .pw label {
    display: grid;
    grid-template-columns: 11em 1fr;
  }
  .pw input {
    background: var(--control);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: var(--r-control);
    padding: 4px 8px;
    font: inherit;
    min-width: 0;
  }
  .pw input[aria-invalid="true"] {
    border-color: var(--error);
  }
  .perms {
    padding-inline-start: 24px !important;
    grid-template-columns: 1fr 1fr;
  }
  .perms legend {
    grid-column: 1 / -1;
  }
  .state {
    color: var(--text) !important;
  }
</style>
