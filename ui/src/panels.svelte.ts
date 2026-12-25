import { save as pickSavePath, open as pickFile } from "@tauri-apps/plugin-dialog";
import {
  a11yCheck,
  a11yFixLanguage,
  a11yFixTitle,
  a11ySaveReport,
  annotsAll,
  commentsExport,
  dataImport,
  docProperties,
  pdfaCheck,
  redactionAudit,
  signaturesCheck,
  type A11yReport,
  type AnnotView,
  type AuditFinding,
  type AuditReport,
  type CertSignature,
  type PdfaLevel,
  type PdfaReport,
} from "./api";
import type { DocOps } from "./docops.svelte";
import { lang, t } from "./i18n.svelte";
import { toasts } from "./notices.svelte";
import { updateSettings } from "./recent";
import { exportNames, nameOf, normalizePath } from "./tabs";
import type { Tool } from "./viewer";

/** The sidebar's panels. */
export type Panel = "pages" | "bookmarks" | "comments" | "signatures" | "pdfa" | "a11y" | "audit" | "changes";

/** The sidebar: which panel is open, and what the document panels read (comments, signatures, PDF/A, accessibility, redaction audit). */
export class Panels {
  constructor(
    private ops: DocOps,
    private setTool: (t: Tool) => void,
  ) {}

  sidebarOpen = $state(false);

  sidebarPanel: Panel = $state("pages");

  certSigs: CertSignature[] | null = $state.raw(null);

  pdfaState: { level: PdfaLevel; report: PdfaReport | null; checking: boolean } | null = $state.raw(null);

  a11yState: { report: A11yReport | null; checking: boolean; defaultTitle: string } | null = $state.raw(null);

  auditState: { report: AuditReport | null; checking: boolean } | null = $state.raw(null);

  // Every annotation of the active document, for the Comments panel; null until asked for.
  comments: AnnotView[] | null = $state.raw(null);

  /** Reads every certificate signature of the active document for the Signatures panel (M18). */
  loadCertSigs = async () => {
    const v = this.ops.viewer;
    if (!v) return;
    if (this.ops.active?.kind === "docx") {
      this.certSigs = [];
      return;
    }
    try {
      const list = await signaturesCheck(v.info.doc);
      if (v === this.ops.viewer) this.certSigs = list;
    } catch (e) {
      this.certSigs = [];
      toasts.error = String(e);
    }
  };

  openSignaturesPanel = () => {
    if (!this.ops.viewer) return;
    if (!this.sidebarOpen) {
      this.sidebarOpen = true;
      updateSettings({ sidebarOpen: true });
    }
    this.setPanel("signatures");
  };

  openPdfa = async (level: PdfaLevel = this.pdfaState?.level ?? "PDF/A-2b") => {
    if (this.ops.refuse(this.ops.active, "pdfDocument")) return;
    const v = this.ops.viewer;
    if (!v) return;
    this.pdfaState = { level, report: this.pdfaState?.report ?? null, checking: true };
    if (!this.sidebarOpen) {
      this.sidebarOpen = true;
      updateSettings({ sidebarOpen: true });
    }
    this.sidebarPanel = "pdfa";
    try {
      const report = await pdfaCheck(v.info.doc, level);
      if (v === this.ops.viewer) this.pdfaState = { level, report, checking: false };
    } catch (e) {
      if (v === this.ops.viewer) this.pdfaState = { level, report: null, checking: false };
      toasts.error = String(e);
    }
  };

  closePdfa = () => {
    this.pdfaState = null;
    if (this.sidebarPanel === "pdfa") this.sidebarPanel = "pages";
  };

  refreshA11y = async () => {
    const v = this.ops.viewer;
    if (!v || this.ops.active?.kind === "docx") return;
    const stem = (this.ops.active?.name ?? "document").replace(/\.pdf$/i, "");
    this.a11yState = {
      report: this.a11yState?.report ?? null,
      checking: true,
      defaultTitle: this.a11yState?.defaultTitle ?? stem,
    };
    try {
      const [report, props] = await Promise.all([
        a11yCheck(v.info.doc),
        docProperties(v.info.doc).catch(() => null),
      ]);
      if (v === this.ops.viewer)
        this.a11yState = {
          report,
          checking: false,
          defaultTitle: props?.title?.trim() || stem,
        };
    } catch (e) {
      if (v === this.ops.viewer) this.a11yState = { report: null, checking: false, defaultTitle: stem };
      toasts.error = String(e);
    }
  };

  openA11y = async () => {
    if (this.ops.refuse(this.ops.active, "pdfDocument")) return;
    if (!this.ops.viewer) return;
    if (!this.sidebarOpen) {
      this.sidebarOpen = true;
      updateSettings({ sidebarOpen: true });
    }
    this.sidebarPanel = "a11y";
    await this.refreshA11y();
  };

  closeA11y = () => {
    this.a11yState = null;
    if (this.sidebarPanel === "a11y") this.sidebarPanel = "pages";
  };

  applyA11yLang = (code: string) => {
    const tab = this.ops.active;
    if (!tab) return;
    void this.ops
      .runEdit(tab.id, (doc) => a11yFixLanguage(doc, code))
      .then(() => {
        toasts.notice = { text: t("a11y.fixedLang", { lang: code }), path: null };
      });
  };

  applyA11yTitle = (title: string | null) => {
    const tab = this.ops.active;
    if (!tab) return;
    void this.ops
      .runEdit(tab.id, (doc) => a11yFixTitle(doc, title))
      .then(() => {
        toasts.notice = { text: t("a11y.fixedTitle"), path: null };
      });
  };

  saveA11yHtmlReport = async () => {
    const v = this.ops.viewer;
    if (!v) return;
    const { stem, dir } = exportNames(this.ops.active);
    const target = await pickSavePath({
      title: t("a11y.reportTitle"),
      defaultPath: `${dir}${stem}-accessibility.html`,
      filters: [{ name: "HTML", extensions: ["html"] }],
    });
    if (!target) return;
    try {
      const savedPath = await a11ySaveReport(v.info.doc, target, lang());
      toasts.notice = { text: t("a11y.reportSaved", { name: nameOf(savedPath) }), path: savedPath };
    } catch (e) {
      toasts.error = String(e);
    }
  };

  refreshAudit = async () => {
    const v = this.ops.viewer;
    if (!v) return;
    this.auditState = { report: this.auditState?.report ?? null, checking: true };
    try {
      const report = await redactionAudit(v.info.doc);
      if (v === this.ops.viewer) this.auditState = { report, checking: false };
    } catch (e) {
      toasts.error = String(e);
      if (v === this.ops.viewer) this.auditState = { report: null, checking: false };
    }
  };

  openAudit = async () => {
    if (this.ops.refuse(this.ops.active, "pdfDocument")) return;
    if (!this.ops.viewer) return;
    if (!this.sidebarOpen) {
      this.sidebarOpen = true;
      updateSettings({ sidebarOpen: true });
    }
    this.sidebarPanel = "audit";
    await this.refreshAudit();
  };

  closeAudit = () => {
    this.auditState = null;
    if (this.sidebarPanel === "audit") this.sidebarPanel = "pages";
  };

  showAuditFinding = (f: AuditFinding) => {
    const v = this.ops.viewer;
    if (!v) return;
    v.navigate(f.page, Math.max(0, f.rect[1] - 0.08));
  };

  exportCommentsFile = async () => {
    if (this.ops.refuse(this.ops.active, "pdfDocument")) return;
    const v = this.ops.viewer;
    if (!v) return;
    const { stem, dir } = exportNames(this.ops.active);
    const target = await pickSavePath({
      defaultPath: `${dir}${stem}.xfdf`,
      filters: [{ name: t("xdata.commentsXfdf"), extensions: ["xfdf"] }],
    });
    if (!target) return;
    try {
      const saved = await commentsExport(v.info.doc, normalizePath(target));
      toasts.notice = { text: t("xdata.exported", { name: nameOf(saved) }), path: saved };
    } catch (e) {
      toasts.error = String(e);
    }
  };

  importDataFile = async () => {
    if (this.ops.refuse(this.ops.active, "pdfDocument")) return;
    const tab = this.ops.active;
    const v = tab?.viewer;
    if (!tab || !v) return;
    const picked = await pickFile({
      title: t("xdata.pickImport"),
      filters: [{ name: t("xdata.pickImport"), extensions: ["xfdf", "fdf", "xml", "csv", "txt"] }],
    });
    const path = typeof picked === "string" ? normalizePath(picked) : null;
    if (!path) return;
    try {
      let counts = { comments: 0, fields: 0 };
      await this.ops.runEdit(tab.id, async (doc) => {
        const r = await dataImport(doc, path);
        counts = { comments: r.comments, fields: r.fields };
        return r;
      });
      const text =
        counts.comments > 0 && counts.fields > 0
          ? t("xdata.importedBoth", { comments: counts.comments, fields: counts.fields })
          : counts.fields > 0
            ? t("xdata.importedFields", { n: counts.fields })
            : t("xdata.importedComments", { n: counts.comments });
      toasts.notice = { text, path: null };
    } catch (e) {
      toasts.error = String(e);
    }
  };

  /** Reads every annotation of the active document for the Comments panel. */
  loadComments = async () => {
    const v = this.ops.viewer;
    if (!v) return;
    try {
      const all = await annotsAll(v.info.doc);
      if (v === this.ops.viewer) this.comments = all;
    } catch (e) {
      this.comments = [];
      toasts.error = String(e);
    }
  };

  /** Goes to an annotation from the Comments panel and selects it. */
  showComment = (a: AnnotView) => {
    const v = this.ops.viewer;
    if (!v) return;
    this.setTool("select");
    v.navigate(a.page, Math.max(0, a.rect[1] - 0.05));
    v.selectAnnot(a);
  };

  toggleSidebar = () => {
    this.sidebarOpen = !this.sidebarOpen;
    if (this.sidebarOpen && this.sidebarPanel === "signatures") void this.loadCertSigs();
    updateSettings({ sidebarOpen: this.sidebarOpen });
  };

  setPanel = (p: Panel) => {
    this.sidebarPanel = p;
    if (p === "comments") void this.loadComments();
    else if (p === "signatures") void this.loadCertSigs();
    else if (p !== "changes" && p !== "pdfa" && p !== "a11y" && p !== "audit")
      updateSettings({ sidebarPanel: p });
  };

  /** Another tab became the active one: its panels are read again when shown. */
  tabChanged() {
    this.comments = null;
    this.certSigs = null;
    this.pdfaState = null;
    this.a11yState = null;
    this.auditState = null;
    if (this.sidebarPanel === "pdfa" || this.sidebarPanel === "a11y" || this.sidebarPanel === "audit")
      this.sidebarPanel = "pages";
    if (this.sidebarOpen && this.sidebarPanel === "comments") void this.loadComments();
    if (this.sidebarOpen && this.sidebarPanel === "signatures") void this.loadCertSigs();
  }

  /** After a change of the active document: what the panels show is read again. */
  changed(rewritten: boolean) {
    if (this.comments !== null) void this.loadComments();
    if (this.sidebarOpen && this.sidebarPanel === "signatures") void this.loadCertSigs();
    else if (this.certSigs !== null) {
      if (rewritten) this.certSigs = null;
      else void this.loadCertSigs();
    }
    if (this.a11yState !== null) void this.refreshA11y();
    if (this.auditState !== null) void this.refreshAudit();
  }

  /** The panel to show: a document panel with nothing read yet shows the pages. */
  shown(compare: boolean): Panel {
    const p = this.sidebarPanel;
    const empty =
      (p === "changes" && !compare) ||
      (p === "pdfa" && !this.pdfaState) ||
      (p === "a11y" && !this.a11yState) ||
      (p === "audit" && !this.auditState);
    return empty ? "pages" : p;
  }

  /** The Changes panel opens (`on`) or closes. */
  compareShown(on: boolean) {
    if (on) {
      this.sidebarOpen = true;
      this.sidebarPanel = "changes";
    } else if (this.sidebarPanel === "changes") this.sidebarPanel = "pages";
  }
}
