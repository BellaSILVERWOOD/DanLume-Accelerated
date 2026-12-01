# -*- coding: utf-8 -*-
"""一次性：把 529 全量班次快照转成 DanLume 种子（课名表在脚本里，快照里没有课名/学分）。

只读 Study/Claude/Fudan/_work/jwgl529_full.json，只写 DanLume-v2/src-tauri/resources/course_seed_529.json。
"""
import json
import os
import re

FUDAN = "E:\\FIles\\Lena\u2018s Files\\Study\\Claude\\Fudan\\_work\\jwgl529_full.json"
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                   "src-tauri", "resources", "course_seed_529.json")

NAMES = {
    "AIE310006": ("人工智能的编程基础", 2.0),
    "MATH10027": ("微积分AII", 6.0),
    "AIE631001": ("人工智能三论", None),
    "GEND10001": ("军事理论", 2.0),
    "GEIP10001": ("马克思主义基本原理", None),
    "GEIP10003": ("毛泽东思想和中国特色社会主义理论体系概论", None),
    "GEPE10024": ("体育（二）", None),
    "GEPE10030": ("体育（二）", None),
    "GEPE10080": ("体育（二）", None),
    "PHYS10002": ("普通物理B", 3.0),
}
TEACHERS = {"AIE631001": ["张帆", "陈平"]}


def teachers_of(t):
    out = []
    for block in t.split(";"):
        parts = block.strip().split()
        if len(parts) >= 4 and parts[-1] not in out:
            out.append(parts[-1])
    return out


def main():
    data = json.load(open(FUDAN, encoding="utf-8"))
    lessons = []
    for course_code, rows in data.items():
        name, credits = NAMES[course_code]
        for row in rows:
            roll = row.get("roll", "") or ""
            a, _, b = roll.partition("/")
            lessons.append({
                "lessonId": str(row.get("lessonId") or row["code"]),
                "code": row["code"],
                "courseCode": course_code,
                "name": name,
                "credits": credits,
                "teachers": TEACHERS.get(course_code) or teachers_of(row.get("t", "")),
                "dept": row.get("dept", ""),
                "exam": row.get("exam", ""),
                "stdCount": int(a) if a.strip().isdigit() else None,
                "limitCount": int(b) if b.strip().isdigit() else None,
                "sel": row.get("sel", ""),
                "blocks": [],
                "unparsed": [row["t"]] if row.get("t") else [],
            })
    lessons.sort(key=lambda x: (x["courseCode"], x["code"]))
    snap = {"semester": "529", "fetched_at": "", "source": "seed",
            "lessons": lessons, "unparsed": []}
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(snap, fh, ensure_ascii=False, indent=1)
    print("lessons:", len(lessons), "->", OUT)


if __name__ == "__main__":
    main()
