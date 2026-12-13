/**
 * Finding paragraphs and items by their text (agents, M14): paragraph ids
 * change when a file is saved, and text does not.
 */

/** Text as compared: Unicode NFC, lower case, runs of space made one. */
export function normText(s: string): string {
  return s.normalize("NFC").toLowerCase().replace(/\s+/g, " ").trim();
}

/** Text of a page item (a text box's text, a table's cells), or "" for others. */
export function itemText(kind: { type: string; text?: string; cells?: string[][] }): string {
  if (kind.type === "text") return kind.text ?? "";
  if (kind.type === "table") return (kind.cells ?? []).map((r) => r.join(" ")).join(" ");
  return "";
}

const head = (s: string) => {
  const t = s.replace(/\s+/g, " ").trim();
  return t.length > 40 ? `${t.slice(0, 40)}…` : t;
};

/**
 * The entry of `list` whose text is `find`: the one whose text is exactly
 * that (spaces and case aside), else the one that contains it. With
 * `occurrence` (from 1), that one of all that contain it, in list order.
 * Throws when none is found or when several are and none is exact.
 */
export function pickByText<T>(
  list: T[],
  textOf: (t: T) => string,
  idOf: (t: T) => string | number,
  find: string,
  what: string,
  occurrence?: number,
): T {
  const want = normText(find);
  if (!want) throw new Error("`find` is empty");
  const hits = list.filter((t) => normText(textOf(t)).includes(want));
  if (!hits.length) throw new Error(`no ${what} has the text "${find}"`);
  if (occurrence !== undefined) {
    if (!Number.isInteger(occurrence) || occurrence < 1 || occurrence > hits.length)
      throw new Error(`\`occurrence\` ${occurrence}: ${hits.length} ${what}(s) have "${find}"`);
    return hits[occurrence - 1];
  }
  if (hits.length === 1) return hits[0];
  const exact = hits.filter((t) => normText(textOf(t)) === want);
  if (exact.length === 1) return exact[0];
  const shown = hits
    .slice(0, 5)
    .map((t) => `${idOf(t)} "${head(textOf(t))}"`)
    .join(", ");
  throw new Error(
    `${hits.length} ${what}s have "${find}": ${shown}${hits.length > 5 ? ", …" : ""}. ` +
      "Give more of the text, `occurrence`, or `id`",
  );
}
