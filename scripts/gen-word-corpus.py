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


# Arabic documents (M8): their text is written beside them as NAME.txt, one
# paragraph a line, so checks know exactly what the PDF should say.
AR_HEAD = "تقرير الربع الأول"
AR_PARAS = [
    "راجعت اللجنة التقرير السنوي قبل الاجتماع، وكانت النتائج متباينة: ارتفعت الإيرادات بنسبة ١٢٪ "
    "بينما انخفضت التكاليف قليلاً، فوافق المجلس على خطة العام المقبل. وطلب عدد من الأعضاء جدولاً "
    "زمنياً أوضح، فوعد المؤلفون بتقديمه في الإصدار القادم.",
    "لا شك أن الطلاب الذين يقرؤون كل يوم يتعلمون أسرع، ولهذا أعدّت المدرسة مكتبة صغيرة في كل صف حتى "
    "يجد كل طالب كتاباً يناسبه، وخصصت حصة أسبوعية للقراءة الحرة.",
    "يكتب الفريق تقاريره ببرنامج Microsoft Word ثم يحفظها بصيغة PDF ويرسلها إلى العملاء قبل 15 مارس 2026، "
    "ويبلغ عدد الصفحات في كل تقرير نحو 40 صفحة.",
]
AR_ITEMS = ["نشر الجدول الزمني المعدّل", "تعيين محللَين اثنين قبل شهر مارس", "مراجعة الميزانية في يونيو"]
AR_VOWELLED = "العِلْمُ نُورٌ وَالجَهْلُ ظَلامٌ، فَاطْلُبِ العِلْمَ مِنَ المَهْدِ إِلَى اللَّحْدِ."


def rtf_text(t):
    """Text for RTF: ASCII as it is, other characters as \\uN? escapes."""
    out = []
    for c in t:
        if c in "\\{}":
            out.append("\\" + c)
        elif ord(c) < 128:
            out.append(c)
        else:
            n = ord(c)
            out.append(f"\\u{n - 65536 if n > 32767 else n}?")
    return "".join(out)


def ar_doc(font, align, vowelled):
    head = "\\fonttbl{\\f0\\fnil\\fcharset178 " + font + ";}"
    rtl = "\\rtlch\\f0"
    b = ["\\pard\\rtlpar\\qr\\sb240\\sa120{" + rtl + "\\b\\fs36 " + rtf_text(AR_HEAD) + "}\\par"]
    for p in AR_PARAS:
        b.append("\\pard\\rtlpar\\" + align + "\\sa160{" + rtl + "\\fs26 " + rtf_text(p) + "}\\par")
    for it in AR_ITEMS:
        b.append("\\pard\\rtlpar\\qr\\fi-360\\ri720\\sa60{" + rtl + "\\fs26 \\bullet\\tab " + rtf_text(it) + "}\\par")
    if vowelled:
        b.append("\\pard\\rtlpar\\qc\\sa160{" + rtl + "\\fs30 " + rtf_text(AR_VOWELLED) + "}\\par")
    body = "\n".join(b)
    rtf = (
        "{\\rtf1\\ansi\\deff0{" + head + "}\n"
        "\\paperw11906\\paperh16838\\margl1440\\margr1440\\margt1440\\margb1440\n" + body + "\n}"
    )
    text = [AR_HEAD, *AR_PARAS, *("• " + it for it in AR_ITEMS)] + ([AR_VOWELLED] if vowelled else [])
    return rtf, "\n".join(text) + "\n"


os.makedirs(OUT, exist_ok=True)
for name, font, align, vowelled in [
    ("ar-report-arial", "Arial", "qj", False),
    ("ar-report-timesnewroman", "Times New Roman", "qj", True),
    ("ar-report-simplifiedarabic", "Simplified Arabic", "qj", True),
    ("ar-report-traditionalarabic", "Traditional Arabic", "qr", True),
    ("ar-report-sakkalmajalla", "Sakkal Majalla", "qj", False),
    ("ar-report-tahoma", "Tahoma", "qr", False),
]:
    rtf, text = ar_doc(font, align, vowelled)
    with open(os.path.join(OUT, name + ".rtf"), "w", encoding="ascii", newline="") as f:
        f.write(rtf)
    with open(os.path.join(OUT, name + ".txt"), "w", encoding="utf-8", newline="") as f:
        f.write(text)
    print("wrote", name)

# Other scripts (M11 stage 6): Hebrew, Greek, Cyrillic, Devanagari and
# Bengali, each with its text beside it as NAME.txt like the Arabic ones.
SCRIPTS = {
    "he": {
        "rtl": True,
        "charset": 177,
        "head": "דוח הרבעון הראשון",
        "paras": [
            "הוועדה בחנה את הדוח השנתי לפני הישיבה, והתוצאות היו מעורבות: ההכנסות עלו בשיעור של 12% "
            "בעוד שהעלויות ירדו מעט, ולכן אישרה ההנהלה את התוכנית לשנה הבאה. כמה חברים ביקשו לוח זמנים "
            "ברור יותר, והכותבים הבטיחו לספק אותו במהדורה הבאה.",
            "אין ספק שתלמידים שקוראים בכל יום לומדים מהר יותר, ולכן הקים בית הספר ספרייה קטנה בכל כיתה "
            "כדי שכל תלמיד ימצא ספר שמתאים לו.",
            "הצוות כותב את הדוחות שלו בתוכנה Microsoft Word, שומר אותם כקובצי PDF ושולח אותם ללקוחות "
            "לפני 15 במרץ 2026.",
        ],
        "items": ["פרסום לוח הזמנים המעודכן", "גיוס שני אנליסטים לפני חודש מרץ", "בדיקת התקציב ביוני"],
        "marked": "בְּרֵאשִׁית בָּרָא אֱלֹהִים אֵת הַשָּׁמַיִם וְאֵת הָאָרֶץ.",
    },
    "el": {
        "rtl": False,
        "charset": 161,
        "head": "Τριμηνιαία έκθεση",
        "paras": [
            "Η επιτροπή εξέτασε την ετήσια έκθεση πριν από τη συνεδρίαση, και τα αποτελέσματα ήταν ανάμεικτα: "
            "τα έσοδα αυξήθηκαν κατά 12% ενώ το κόστος μειώθηκε ελαφρά, οπότε το συμβούλιο ενέκρινε το σχέδιο "
            "για το επόμενο έτος. Αρκετά μέλη ζήτησαν σαφέστερο χρονοδιάγραμμα.",
            "Οι μαθητές που διαβάζουν κάθε μέρα μαθαίνουν γρηγορότερα, γι' αυτό το σχολείο έφτιαξε μια μικρή "
            "βιβλιοθήκη σε κάθε τάξη, ώστε κάθε μαθητής να βρίσκει ένα βιβλίο που του ταιριάζει.",
            "Η ομάδα γράφει τις εκθέσεις της στο Microsoft Word, τις αποθηκεύει ως PDF και τις στέλνει στους "
            "πελάτες πριν από τις 15 Μαρτίου 2026.",
        ],
        "items": ["Δημοσίευση του νέου χρονοδιαγράμματος", "Πρόσληψη δύο αναλυτών πριν από τον Μάρτιο"],
        "marked": "Ἐν ἀρχῇ ἦν ὁ λόγος, καὶ ὁ λόγος ἦν πρὸς τὸν θεόν.",
    },
    "ru": {
        "rtl": False,
        "charset": 204,
        "head": "Квартальный отчёт",
        "paras": [
            "Комиссия рассмотрела годовой отчёт перед заседанием, и результаты оказались неоднозначными: "
            "выручка выросла на 12%, а расходы немного снизились, поэтому совет утвердил план на следующий год. "
            "Несколько членов попросили более ясный график работ.",
            "Ученики, которые читают каждый день, учатся быстрее, поэтому школа устроила небольшую библиотеку "
            "в каждом классе, чтобы каждый нашёл книгу по душе.",
            "Команда пишет отчёты в Microsoft Word, сохраняет их в формате PDF и отправляет клиентам до "
            "15 марта 2026 года. Ґанок їхнього будинку освітлює єдиний ліхтар.",
        ],
        "items": ["Опубликовать обновлённый график", "Нанять двух аналитиков до марта"],
        "marked": None,
    },
    "hi": {
        "rtl": False,
        "charset": 0,
        "head": "पहली तिमाही की रिपोर्ट",
        "paras": [
            "समिति ने बैठक से पहले वार्षिक रिपोर्ट की समीक्षा की, और परिणाम मिले-जुले रहे: आय में 12% की "
            "वृद्धि हुई जबकि लागत थोड़ी कम हुई, इसलिए बोर्ड ने अगले वर्ष की योजना को स्वीकृति दी।",
            "इसमें कोई संदेह नहीं कि जो छात्र हर दिन पढ़ते हैं वे जल्दी सीखते हैं, इसलिए विद्यालय ने हर कक्षा "
            "में एक छोटा पुस्तकालय बनाया।",
            "टीम अपनी रिपोर्ट Microsoft Word में लिखती है, उन्हें PDF के रूप में सहेजती है और 15 मार्च 2026 "
            "से पहले ग्राहकों को भेजती है।",
        ],
        "items": ["संशोधित समय-सारणी प्रकाशित करना", "मार्च से पहले दो विश्लेषकों की नियुक्ति"],
        "marked": None,
    },
    "bn": {
        "rtl": False,
        "charset": 0,
        "head": "প্রথম ত্রৈমাসিকের প্রতিবেদন",
        "paras": [
            "সভার আগে কমিটি বার্ষিক প্রতিবেদন পর্যালোচনা করেছে, এবং ফলাফল মিশ্র ছিল: আয় ১২% বেড়েছে আর "
            "খরচ সামান্য কমেছে, তাই পরিচালনা পর্ষদ আগামী বছরের পরিকল্পনা অনুমোদন করেছে।",
            "যে শিক্ষার্থীরা প্রতিদিন পড়ে তারা দ্রুত শেখে, তাই বিদ্যালয় প্রতিটি শ্রেণিকক্ষে একটি ছোট পাঠাগার "
            "তৈরি করেছে।",
            "দলটি Microsoft Word-এ প্রতিবেদন লেখে, PDF হিসেবে সংরক্ষণ করে এবং ১৫ মার্চ ২০২৬-এর আগে গ্রাহকদের "
            "কাছে পাঠায়।",
        ],
        "items": ["সংশোধিত সময়সূচি প্রকাশ", "মার্চের আগে দুজন বিশ্লেষক নিয়োগ"],
        "marked": None,
    },
}


def script_doc(lang, font, align):
    sc = SCRIPTS[lang]
    rtl = sc["rtl"]
    head = "\\fonttbl{\\f0\\fnil\\fcharset" + str(sc["charset"]) + " " + font + ";}"
    # Right-to-left runs as in the Arabic files; the others are plain runs
    # (with \ltrch or \af0 Word set some paragraphs bold, italic or in small
    # capitals).
    run = "\\rtlch\\f0" if rtl else "\\f0"
    par = "\\pard\\rtlpar" if rtl else "\\pard"
    start = "qr" if rtl else "ql"
    b = [par + "\\" + start + "\\sb240\\sa120{" + run + "\\b\\fs36 " + rtf_text(sc["head"]) + "}\\par"]
    for p in sc["paras"]:
        b.append(par + "\\" + align + "\\sa160{" + run + "\\fs24 " + rtf_text(p) + "}\\par")
    for it in sc["items"]:
        side = "\\ri720" if rtl else "\\li720"
        b.append(par + "\\" + start + "\\fi-360" + side + "\\sa60{" + run + "\\fs24 \\bullet\\tab " + rtf_text(it) + "}\\par")
    if sc["marked"]:
        b.append(par + "\\qc\\sa160{" + run + "\\fs28 " + rtf_text(sc["marked"]) + "}\\par")
    rtf = (
        "{\\rtf1\\ansi\\deff0{" + head + "}\n"
        "\\paperw11906\\paperh16838\\margl1440\\margr1440\\margt1440\\margb1440\n" + "\n".join(b) + "\n}"
    )
    text = [sc["head"], *sc["paras"], *("• " + it for it in sc["items"])] + ([sc["marked"]] if sc["marked"] else [])
    return rtf, "\n".join(text) + "\n"


for name, lang, font, align in [
    ("he-report-arial", "he", "Arial", "qj"),
    ("he-report-timesnewroman", "he", "Times New Roman", "qr"),
    ("el-report-calibri", "el", "Calibri", "qj"),
    ("el-report-timesnewroman", "el", "Times New Roman", "ql"),
    ("ru-report-calibri", "ru", "Calibri", "qj"),
    ("ru-report-timesnewroman", "ru", "Times New Roman", "ql"),
    ("hi-report-nirmala", "hi", "Nirmala UI", "ql"),
    ("bn-report-nirmala", "bn", "Nirmala UI", "ql"),
]:
    rtf, text = script_doc(lang, font, align)
    with open(os.path.join(OUT, name + ".rtf"), "w", encoding="ascii", newline="") as f:
        f.write(rtf)
    with open(os.path.join(OUT, name + ".txt"), "w", encoding="utf-8", newline="") as f:
        f.write(text)
    print("wrote", name)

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
