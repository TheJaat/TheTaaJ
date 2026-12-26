#!/usr/bin/env python3
"""Writes ttf/tests/shaping.txt (K117): what HarfBuzz makes of words of
every script TheTaaJ shapes, with the fonts it carries - the reference
ttf's shaper is tested against (ttf's test shaping_matches_harfbuzz).

    python3 tools/shaping-reference.py > ttf/tests/shaping.txt

It needs uharfbuzz (pip install uharfbuzz). Each line: the font's file
(in fonts/disk), the word, then each glyph as id@x,y - its origin in
font units from the word's start (y up) - and the word's advance.
"""

import os
import sys

import uharfbuzz as hb

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

WORDS = {
    "NotoSansDevanagari-Regular.ttf": "नमस्ते हिन्दी क्षत्रिय र्क र्कि र्का कृष्ण प्रेम श्री द्वार स्थिति अर्थ धर्म की क्त्व ज्ञान ट्र द्ध पढ़ाई कर्म्य हिं सूर्य दर्शन विद्या क़िला ज़्यादा क्‍ष क्‌ष र्‍क उत्तर्प्रदेश पुष्प्र्य ि क् राष्ट्र संस्कृत भारत आत्मा श्रृंगार ह्न ह्य ङ्क्ष",
    "NotoSansBengali-Regular.ttf": "বাংলা কি কো কৌ র্ক ক্ষ স্ত্র বৌদ্ধ আমার সোনার ভাষা প্রেম কর্ম ৎ উৎসব শ্রী রবীন্দ্রনাথ ক্ত জ্ঞান য়ে র‍্যা ব্যাংক",
    "NotoSansGurmukhi-Regular.ttf": "ਪੰਜਾਬੀ ਕਿ ਪ੍ਰ ਸ੍ਵ ਗੁਰਮੁਖੀ ਸਤਿ ਸ਼੍ਰੀ ਧੰਨਵਾਦ ਪੱਕਾ ਖ਼ਾਲਸਾ ਦ੍ਰਿ",
    "NotoSansGujarati-Regular.ttf": "ગુજરાતી કિ ર્ક ક્ષ પ્ર ધર્મ સ્ત્રી નમસ્તે શ્રી દ્રષ્ટિ ત્ર",
    "NotoSansOriya-Regular.ttf": "ଓଡ଼ିଆ କି ର୍କ କ୍ଷ କୋ ଭାଷା ପ୍ରେମ କ୍ତ ଶ୍ରୀ ବିଦ୍ୟା ବିଜୟ ଯୋଗ ୱେବ ଭାରତ ଢ଼କ",
    "NotoSansTamil-Regular.ttf": "தமிழ் கொ கோ கௌ க்ஷ ஸ்ரீ தெ வணக்கம் ஸ்ரீ க்ஷ் ஸ்ரீநிவாசன் பொன்னியின் செல்வன் கை",
    "NotoSansTelugu-Regular.ttf": "తెలుగు కి క్ష ర్క క్ర శ్రీ భాష స్త్రీ ర్కి క్కొ నమస్కారం",
    "NotoSansKannada-Regular.ttf": "ಕನ್ನಡ ಕಿ ಕ್ಷ ರ್ಕ ಕೊ ಶ್ರೀ ಕರ್ನಾಟಕ ಸ್ತ್ರೀ ಕೈ ರ್ಕಿ",
    "NotoSansMalayalam-Regular.ttf": "മലയാളം കി ക്ഷ കൊ ക്ര ന്റ ന്‍ ര്‍ ക്ക ത്ര സ്ത്രീ കൈ കൌ",
    "NotoSansThai-Regular.ttf": "ภาษาไทย กี่ ที่ น้ำ สวัสดี ปู่ ญี่ปุ่น ก่ำ",
}


def main():
    out = sys.stdout
    out.write("# Written by tools/shaping-reference.py with HarfBuzz " + hb.version_string() + " (uharfbuzz " + hb.__version__ + ").\n")
    for name, words in WORDS.items():
        blob = hb.Blob.from_file_path(os.path.join(HERE, "fonts", "disk", name))
        face = hb.Face(blob)
        font = hb.Font(face)
        for word in words.split():
            buf = hb.Buffer()
            buf.add_str(word)
            buf.guess_segment_properties()
            hb.shape(font, buf, {})
            pen, glyphs = 0, []
            for info, pos in zip(buf.glyph_infos, buf.glyph_positions):
                glyphs.append(f"{info.codepoint}@{pen + pos.x_offset},{pos.y_offset}")
                pen += pos.x_advance
            out.write(f"{name}\t{word}\t{' '.join(glyphs)}\t{pen}\n")


if __name__ == "__main__":
    main()
