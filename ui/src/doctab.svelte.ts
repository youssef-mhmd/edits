import { formatSize, t } from "./i18n.svelte";
import {
  cleanDoc,
  compressDoc,
  docIsSigned,
  docProperties,
  flattenDoc,
  hiddenData,
  propsSet,
  protectDoc,
  redactApply,
  securityInfo,
  signaturesCheck,
  signCertificate,
  type Clean,
  type CompressLevel,
  type DocProperties,
  type HiddenData,
  type Properties,
  type Protection,
  type Saved,
  type SecurityInfo,
  type SignCertRequest,
} from "./api";
import type { DocOps } from "./docops.svelte";
import { fromChanged, fromRewrite } from "./editqueue";
import { toasts } from "./notices.svelte";
import type { Panels } from "./panels.svelte";
import type { CertDraft } from "./SignCertDialog.svelte";
import type { Tool } from "./viewer";

/** The Document tab's commands and the dialogs they open (`DocTabDialogs.svelte`). */
export class DocumentTab {
  constructor(
    private ops: DocOps,
    private panels: Panels,
    private shell: { setTool(t: Tool): void; tool(): Tool },
  ) {}

  flattenAsk = $state(false);
  // Document tab: applying redaction marks is being asked about.
  redactAsk = $state(false);
  // True when the active document has certificate signatures (for Protect/Clean/Compress/Redact dialogs).
  dialogSigned = $state(false);
  // Certificate signing dialog (M18) and its in-progress form when paused to draw a box.
  certDialog = $state(false);
  certDraft: CertDraft | null = $state(null);
  certFields: string[] = $state.raw([]);
  // Document tab: protection being chosen (the document's current one).
  protectInfo: SecurityInfo | null = $state(null);
  propsInfo: DocProperties | null = $state(null);
  cleanFound: HiddenData | null = $state(null);
  /** The file's size while the Compress dialog is open. */
  compressSize: number | null = $state(null);
  exportOpen = $state(false);
  dataExportOpen = $state(false);

  flatten = () => {
    this.flattenAsk = false;
    const tab = this.ops.active;
    if (tab) void this.ops.runEdit(tab.id, (doc) => flattenDoc(doc));
  };

  openProtect = async () => {
    const v = this.ops.active?.viewer;
    if (!v || this.ops.refuse(this.ops.active, "pdfDocument")) return;
    try {
      const [info, signed] = await Promise.all([
        securityInfo(v.info.doc),
        docIsSigned(v.info.doc).catch(() => false),
      ]);
      this.dialogSigned = signed;
      this.protectInfo = info;
    } catch (e) {
      toasts.error = String(e);
    }
  };

  /** Saves the active document protected as `p`; throws what went wrong. */
  applyProtection = async (p: Protection, allowBreakSignatures = false): Promise<void> => {
    const tab = this.ops.active;
    if (!tab?.viewer) return;
    await this.ops.queue.run(
      tab.id,
      async (doc) => {
        const r = await protectDoc(doc, p, null, allowBreakSignatures);
        this.ops.queue.apply(tab.id, fromRewrite(r));
        toasts.notice = { text: t(p.kind === "remove" ? "prot.removed" : "prot.done"), path: null };
      },
      { onEditing: "finish" },
    );
  };

  openProperties = async () => {
    const v = this.ops.active?.viewer;
    if (!v || this.ops.refuse(this.ops.active, "pdfDocument")) return;
    try {
      this.propsInfo = await docProperties(v.info.doc);
    } catch (e) {
      toasts.error = String(e);
    }
  };

  /** Changes the active document's properties (an undo step); throws what went wrong. */
  applyProperties = async (p: Properties): Promise<void> => {
    const tab = this.ops.active;
    if (!tab?.viewer) return;
    await this.ops.queue.run(
      tab.id,
      async (doc) => this.ops.queue.apply(tab.id, fromChanged(await propsSet(doc, p))),
      {
        onEditing: "finish",
      },
    );
  };

  openClean = async () => {
    const v = this.ops.active?.viewer;
    if (!v || this.ops.refuse(this.ops.active, "pdfDocument")) return;
    try {
      const [found, signed] = await Promise.all([
        hiddenData(v.info.doc),
        docIsSigned(v.info.doc).catch(() => false),
      ]);
      this.dialogSigned = signed;
      this.cleanFound = found;
    } catch (e) {
      toasts.error = String(e);
    }
  };

  openCompress = async () => {
    const v = this.ops.active?.viewer;
    if (!v || this.ops.refuse(this.ops.active, "pdfDocument")) return;
    try {
      const [props, signed] = await Promise.all([
        docProperties(v.info.doc),
        docIsSigned(v.info.doc).catch(() => false),
      ]);
      this.dialogSigned = signed;
      this.compressSize = props.size;
    } catch (e) {
      toasts.error = String(e);
    }
  };

  openRedactAsk = async () => {
    const v = this.ops.active?.viewer;
    if (!v || this.ops.refuse(this.ops.active, "pdfDocument")) return;
    this.dialogSigned = await docIsSigned(v.info.doc).catch(() => false);
    this.redactAsk = true;
  };

  openCertSign = async (field?: string) => {
    if (this.ops.refuse(this.ops.active, "pdfDocument")) return;
    const v = this.ops.active?.viewer;
    if (!v) return;
    let unsigned: string[] = [];
    try {
      const list = await signaturesCheck(v.info.doc);
      if (v === this.ops.viewer) this.panels.certSigs = list;
      unsigned = list.filter((s) => !s.signed && !s.read_only).map((s) => s.field);
    } catch {
      // Leave empty if signature fields cannot be read.
    }
    this.certFields = unsigned;
    const pickedField = field ?? (unsigned.length ? unsigned[0] : "");
    this.certDraft = {
      certPath: this.certDraft?.certPath ?? "",
      password: "",
      mode: field ? "field" : unsigned.length ? "field" : "box",
      field: pickedField,
      page: null,
      rect: null,
      picture: null,
      reason: "",
      location: "",
    };
    this.certDialog = true;
  };

  startCertBoxDraw = (draft: CertDraft) => {
    this.certDraft = draft;
    this.certDialog = false;
    this.shell.setTool("certsign");
  };

  /** Signs the active document with a certificate; throws what went wrong. */
  applyCertSign = async (req: SignCertRequest): Promise<void> => {
    const tab = this.ops.active;
    if (!tab?.viewer) return;
    await this.ops.queue.run(
      tab.id,
      async (doc) => {
        const r = await signCertificate(doc, req);
        this.ops.queue.apply(tab.id, fromRewrite(r));
        toasts.notice = {
          text: t(r.left_out ? "csig.doneLeftOut" : "csig.done", { signer: r.signer, field: r.field }),
          path: null,
        };
      },
      { onEditing: "finish" },
    );
  };

  /**
   * Saves the active document written anew by `fn` (cleaned, compressed),
   * then shows it again from the saved file and tells `message`; throws
   * what went wrong.
   */
  rewriteSave = async <R extends Saved>(
    fn: (doc: number) => Promise<R>,
    message: (r: R) => string,
  ): Promise<void> => {
    const tab = this.ops.active;
    if (!tab?.viewer) return;
    await this.ops.queue.run(
      tab.id,
      async (doc) => {
        const r = await fn(doc);
        this.ops.queue.apply(tab.id, fromRewrite(r));
        toasts.notice = { text: message(r), path: null };
      },
      { onEditing: "finish" },
    );
  };

  applyClean = (c: Clean, allowBreakSignatures = false) =>
    this.rewriteSave(
      (doc) => cleanDoc(doc, c, null, allowBreakSignatures),
      () => t("clean.done"),
    );

  applyCompress = (level: CompressLevel, allowBreakSignatures = false) =>
    this.rewriteSave(
      (doc) => compressDoc(doc, level, null, allowBreakSignatures),
      (r) =>
        r.compressed.after < r.compressed.before
          ? t("compress.done", {
              before: formatSize(r.compressed.before),
              after: formatSize(r.compressed.after),
            })
          : t("compress.same"),
    );

  /** Saves the active document with its redaction marks applied; `allowBreak` breaks its signatures. */
  applyRedactions = (allowBreak: boolean) => {
    this.redactAsk = false;
    const tab = this.ops.active;
    if (!tab?.viewer) return;
    void this.ops.queue
      .run(
        tab.id,
        async (doc) => {
          const r = await redactApply(doc, null, allowBreak);
          this.ops.queue.apply(tab.id, fromRewrite(r));
          if (this.shell.tool() === "redact") this.shell.setTool("select");
          const d = r.redacted;
          toasts.notice = {
            text: t("redact.done", {
              glyphs: d.glyphs,
              images: d.images,
              paths: d.paths,
              annots: d.annots,
              fields: d.fields,
            }),
            path: null,
          };
        },
        { onEditing: "finish" },
      )
      .catch((e) => {
        toasts.error = String(e);
      });
  };

  /** A box was drawn for a certificate signature: back to the dialog with it. */
  certBox = (p: number, rect: [number, number, number, number]) => {
    this.shell.setTool("select");
    const base: CertDraft = this.certDraft ?? {
      certPath: "",
      password: "",
      mode: "box",
      field: "",
      page: null,
      rect: null,
      picture: null,
      reason: "",
      location: "",
    };
    this.certDraft = { ...base, mode: "box", page: p, rect };
    this.certDialog = true;
  };
}
