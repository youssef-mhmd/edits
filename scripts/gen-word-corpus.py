"""Word documents for the corpus (M7: editing text in Word PDFs), written as
RTF; scripts/gen-word-corpus.ps1 has Word open each and export it to PDF,
so the PDFs are laid out and written by Word.

    python -I scripts/gen-word-corpus.py
"""

import os

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "corpus", "files", "word")

LOREM = (
    "The quick brown fox jumps over the lazy dog, and the committee reviewed the annual report before the meeting. "
    "Results were mixed: revenue rose by 12% while costs fell slightly, so the board approved the plan for next year. "
    "Several members asked for a clearer timeline, which the authors agreed to provide in the following edition."
)


def esc(t):
    return t.replace("\\", "\\\\").replace("{", "\\{").replace("}", "\\}")


def doc(font, body):
    return (
        "{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0 " + font + ";}}\n"
        "\\paperw11906\\paperh16838\\margl1440\\margr1440\\margt1440\\margb1440\n" + body + "\n}"
    )


def report(font):
    b = []
    b.append("\\pard\\sb240\\sa120\\b\\fs36 " + "Quarterly Report" + "\\b0\\fs22\\par")
    for i in range(3):
        extra = ""
        if i == 0:
            extra = (
                " Water is H{\\sub 2}O and the area is 5 m{\\super 2}."
                "{\\super\\chftn}{\\footnote\\pard\\fs18{\\super\\chftn} Figures are unaudited.}"
            )
        b.append("\\pard\\qj\\sa160\\fs22 " + esc(LOREM) + extra + "\\par")
    b.append("\\pard\\sb200\\sa100\\b\\fs28 Next steps\\b0\\fs22\\par")
    for item in ["Publish the revised timeline", "Hire two analysts before March", "Review the budget in June"]:
        b.append("\\pard\\fi-360\\li720\\sa60\\fs22 \\bullet\\tab " + esc(item) + "\\par")
    b.append(
        "\\pard\\ql\\sa160 Bold, italic and underlined words: {\\b important}, {\\i emphasised}, {\\ul underlined}.\\par"
    )
    rows = [["Region", "Q1", "Q2"], ["North", "1,200", "1,350"], ["South", "980", "1,105"]]
    for r in rows:
        b.append(
            "\\trowd\\trgaph108"
            + "".join(f"\\clbrdrt\\brdrs\\clbrdrl\\brdrs\\clbrdrb\\brdrs\\clbrdrr\\brdrs\\cellx{2400 * (k + 1)}" for k in range(3))
            + "".join(f"\\pard\\intbl {esc(c)}\\cell" for c in r)
            + "\\row"
        )
    b.append("\\pard\\par")
    return doc(font, "\n".join(b))


def newsletter():
    b = ["\\pard\\qc\\fs40 Newsletter\\par", "\\pard\\qr\\fs22 28 November 2026\\par", "\\sect\\sbknone\\cols2\\colsx720"]
    for _ in range(6):
        b.append("\\pard\\qj\\sa160\\fs22 " + esc(LOREM) + "\\par")
    return doc("Calibri", "\n".join(b))


def letter():
    lines = [
        "Dear Ms Carter,",
        "",
        "Thank you for your letter of 12 November. We have checked the account and corrected the invoice.",
        "The new total is 1,240.00 EUR, due on 15 December.",
        "",
        "Kind regards,",
        "Daniel Moore",
    ]
    return doc("Arial", "\n".join("\\pard\\ql\\fs22 " + esc(l) + "\\par" for l in lines))


os.makedirs(OUT, exist_ok=True)
files = {
    "report-calibri.rtf": report("Calibri"),
    "report-timesnewroman.rtf": report("Times New Roman"),
    "report-cambria.rtf": report("Cambria"),
    "newsletter-columns.rtf": newsletter(),
    "letter-arial.rtf": letter(),
}
for name, text in files.items():
    with open(os.path.join(OUT, name), "w", encoding="ascii", newline="") as f:
        f.write(text)
    print("wrote", name)
