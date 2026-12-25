import type { Extra } from "./CommandPalette.svelte";
import { t, type LangSetting } from "./i18n.svelte";
import { applyLook, type Theme } from "./look";
import { toasts } from "./notices.svelte";
import { settings, updateSettings } from "./recent";
import { findUpdate, installUpdate, type Update } from "./update";

/** The shell's own settings (look, ribbon, tips, agents) and updates. */
export class Prefs {
  settingsOpen = $state(false);
  theme: Theme = $state("system");
  language: LangSetting = $state("system");
  ribbonSingle = $state(false);
  paletteOpen = $state(false);
  /** The tips card, asked for from the command palette. */
  tipsOpen = $state(false);
  /** First run: the tips card on the start page until it is closed. */
  tipsFirst = $state(false);
  checkUpdates = $state(true);
  /** AI agents may control the app (Settings). */
  agentsOn = $state(true);
  update: Update | null = $state.raw(null);
  updatePct = $state(-1); // -1 until installing

  updateTimer = 0;

  /** Takes the saved settings; the tips card shows on the first run, and updates are looked for. */
  load() {
    const s = settings();
    this.theme = s.theme;
    this.language = s.language;
    this.checkUpdates = s.checkUpdates;
    this.agentsOn = s.agents !== false;
    this.ribbonSingle = s.ribbonSingle;
    // First run: the tips card, once the window has settled.
    if (!s.tipsSeen) setTimeout(() => (this.tipsFirst = true), 1500);
    applyLook(this.theme, this.language);
    // Look for an update once start-up is well over, then every few hours.
    this.watchUpdates();
  }

  closeTips = () => {
    this.tipsOpen = false;
    this.tipsFirst = false;
    updateSettings({ tipsSeen: true });
  };

  /** The settings, as commands in the palette. */
  settingCommands = (): Extra[] => {
    const set = (patch: Partial<{ theme: Theme; language: LangSetting }>) => () =>
      this.changeSettings({
        theme: this.theme,
        language: this.language,
        checkUpdates: this.checkUpdates,
        ...patch,
      });
    const g = t("pal.settings");
    return [
      { id: "th-light", label: t("pal.themeLight"), group: g, icon: "sun", run: set({ theme: "light" }) },
      { id: "th-dark", label: t("pal.themeDark"), group: g, icon: "moon", run: set({ theme: "dark" }) },
      { id: "th-sys", label: t("pal.themeSystem"), group: g, icon: "monitor", run: set({ theme: "system" }) },
      { id: "lg-en", label: "English", group: g, icon: "language", run: set({ language: "en" }) },
      { id: "lg-ar", label: "العربية", group: g, icon: "language", run: set({ language: "ar" }) },
      {
        id: "lg-sys",
        label: t("pal.langSystem"),
        group: g,
        icon: "language",
        run: set({ language: "system" }),
      },
      { id: "rib", label: t("rib.single"), group: g, icon: "collapse", run: this.toggleRibbon },
      { id: "tips", label: t("tips.show"), group: g, icon: "tip", run: () => (this.tipsOpen = true) },
      {
        id: "set",
        label: t("pal.allSettings"),
        group: g,
        icon: "settings",
        run: () => (this.settingsOpen = true),
      },
    ];
  };

  toggleRibbon = () => {
    this.ribbonSingle = !this.ribbonSingle;
    updateSettings({ ribbonSingle: this.ribbonSingle });
  };

  changeSettings = (s: { theme: Theme; language: LangSetting; checkUpdates: boolean }) => {
    this.theme = s.theme;
    this.language = s.language;
    this.checkUpdates = s.checkUpdates;
    applyLook(this.theme, this.language);
    updateSettings(s);
  };

  checkForUpdate = async (): Promise<string | null> => {
    const u = await findUpdate();
    if (u) this.update = u;
    return u?.version ?? null;
  };

  /** How often a running edits looks for an update again. */
  readonly UPDATE_EVERY_MS = 4 * 60 * 60 * 1000;

  /** Looks for an update now and then every few hours, while the setting is on. */
  watchUpdates = () => {
    const look = () => {
      // Nothing to do while one is shown or being installed; never in tests.
      if (!this.checkUpdates || this.update || navigator.webdriver) return;
      void this.checkForUpdate().catch(() => {});
    };
    setTimeout(look, 5000);
    clearInterval(this.updateTimer);
    this.updateTimer = window.setInterval(look, this.UPDATE_EVERY_MS);
  };

  install = async () => {
    if (!this.update) return;
    this.updatePct = 0;
    try {
      await installUpdate(this.update, (pct) => (this.updatePct = pct));
    } catch (e) {
      this.updatePct = -1;
      toasts.error = t("up.failed", { error: String(e) });
    }
  };
}
