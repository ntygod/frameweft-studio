"""Small visual reference, traced on the source crops with a 25px grid.
For development only. These approximate polygons are never given to fw.
Exclude the ambiguous antennae from the main wing polygon. Separately
evaluate the two very thin fins at each visible sample and exposed antennae.
"""

from pathlib import Path
import sys
import numpy as np
import cv2 as cv
import json

root = Path(".ai-work/deep/vos")
fish = {
    0: (
        "325,0 360,0 370,13 365,54 369,82 362,94 349,105 357,141 358,182 349,211 337,224 301,223 280,215 275,175 278,153 288,131 310,98 334,72 336,56 339,66 357,42",
        "233,143 244,147 276,151 276,154 249,152 237,147",
        "357,172 373,179 392,190 394,193 369,180 357,175",
    ),
    23: (
        "316,0 344,0 358,18 356,56 365,76 356,96 341,112 318,117 334,145 346,171 351,205 343,246 334,262 308,265 282,258 265,234 262,195 277,142 296,105 313,79 348,54",
        "207,179 224,174 243,171 266,178 262,192 241,193 221,189",
        "348,181 363,184 381,192 375,200 351,201",
    ),
    57: (
        "296,0 310,0 326,35 323,74 330,95 318,118 283,135 296,161 329,234 336,269 332,319 318,346 306,351 269,346 252,329 240,291 245,207 235,183 235,159 243,145 255,140 271,105 288,84 316,68",
        "179,238 199,230 221,230 235,236 241,249 239,261 211,254 188,245",
        "328,236 345,236 370,247 366,260 340,264 332,249",
    ),
    86: (
        "254,0 268,0 261,39 264,84 255,103 239,118 204,129 210,153 237,195 246,166 247,206 264,231 282,268 289,319 284,374 266,402 244,408 216,403 193,389 181,358 182,316 195,242 173,215 158,183 159,156 172,141 195,132 218,100 242,85 252,66",
        "111,286 135,297 180,302 180,307 135,302",
        "287,310 311,312 340,306 345,309 332,322 318,324 286,320",
    ),
    101: (
        "220,0 235,0 227,39 225,69 217,99 182,122 174,143 183,166 211,203 223,186 225,227 248,271 259,330 253,381 245,410 229,424 193,426 167,418 155,399 150,366 150,337 170,263 141,224 127,191 127,166 140,148 165,132 178,111 218,76",
        "80,309 104,319 151,322 151,332 109,328 95,320",
        "259,335 279,341 313,335 320,338 315,345 301,351 278,350 258,343",
    ),
    119: (
        "199,0 207,0 198,45 190,88 179,105 157,125 154,152 192,219 201,199 203,241 224,283 236,343 226,402 214,428 190,442 165,440 141,427 126,402 121,366 124,328 153,263 127,230 110,190 116,155 132,138 152,130 167,100 187,77",
        "51,326 74,335 119,337 126,335 124,352 78,345 64,335",
        "234,358 260,364 301,364 292,369 278,371 234,361",
    ),
}
wing = {
    0: (
        "179,80 226,91 249,99 294,94 370,96 459,111 533,138 576,161 595,192 590,217 563,235 473,255 447,269 431,301 396,333 352,354 316,360 279,354 254,327 245,264 229,207 211,172 187,140",
        "181,98 146,61 118,37 106,35",
        "183,102 130,57 107,48 99,54",
    ),
    26: (
        "225,123 265,141 276,148 331,139 435,139 511,152 593,178 628,205 635,230 624,250 599,268 523,282 499,295 473,338 436,371 389,394 350,401 314,384 297,347 261,256 249,223 227,207 222,174",
        "227,125 181,96 153,86 147,94",
        "221,119 181,104 149,100 132,111",
    ),
    84: (
        "229,246 264,262 299,264 374,282 453,315 523,353 560,383 568,414 551,439 470,456 447,499 402,524 297,524 261,484 233,351 220,315",
        "237,238 190,204 155,183 143,190",
        "224,266 193,269 159,278",
    ),
    119: (
        "230,185 266,207 347,191 438,192 496,207 542,220 578,245 595,286 593,318 470,344 434,377 392,416 334,434 299,432 272,417 253,383 227,288 207,252",
        "241,192 212,162 182,142 157,127",
        "225,236 195,219 170,235 155,242",
    ),
}


def evaluate(name, labels, offset, dims, tag):
    out = []
    x, y = offset
    w, h = dims
    for t, parts in labels.items():
        a = (
            cv.imread(str(root / (name + tag) / f"{t:06}.png"), -1)[y : y + h, x : x + w, 3].astype("float32")
            / 255.0
        )
        body = np.zeros_like(a)
        strands = []
        for j, s in enumerate(parts):
            shape = np.array([list(map(int, k.split(","))) for k in s.split()])
            layer = np.zeros_like(a)
            if name == "wing" and j:
                cv.polylines(layer, [shape], False, 1, 4)
            else:
                cv.fillPoly(layer, [shape], 1)
                body = np.maximum(body, layer)
            if j:
                strands.append(layer)
        A = body > 0.5
        B = a > 0.5
        # Coverage at annotated stroke pixels is a proxy, not a ground truth alpha.
        inside = [np.round(a[c > 0].mean(), 3).item() for c in strands]
        outside = cv.dilate(body, np.ones((9, 9), "uint8")) < 0.5
        out.append(
            {
                "f": t,
                "iou": round((A & B).sum() / (A | B).sum(), 4),
                "thin": inside,
                "excess": int(a[outside].sum()),
            }
        )
    (root / (name + tag + "-metrics.json")).write_text(json.dumps(out, indent=1))
    print(
        name,
        tag,
        "meanIoU",
        np.round(np.mean([r["iou"] for r in out]), 3),
        "thin",
        np.round(np.mean([r["thin"] for r in out]), 3),
        "extra",
        np.round(np.mean([r["excess"] for r in out]), 1),
    )
    print([(r["f"], float(r["iou"]), np.round(r["thin"], 2).tolist(), r["excess"]) for r in out])


def leaf(tag):
    # Empty background immediately below the abdomen, both sides of
    # the leaf vein. Sum of opacity in equivalent solid pixels.
    path = root / f"nectar{tag}" / "000075.png"
    if not path.is_file():
        return
    a = cv.imread(str(path), -1)
    if a is None:
        return
    print(tag, "leaf-75", round(a[559:617, 800:914, 3].sum() / 255.0, 1))


for tag in sys.argv[1:]:
    leaf(tag)
    evaluate("fish", fish, (230, 0), (450, 475), tag)
    evaluate("wing", wing, (650, 240), (750, 525), tag)
