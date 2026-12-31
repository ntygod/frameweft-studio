"""Analyse real exported alpha. No mask or path in this file goes to the tracker."""

import cv2 as cv
from pathlib import Path
from math import sin
import numpy as np, sys

p = Path(".ai-work/deep/vos")


def frame(folder, i):
    return (
        cv.imread(str(p / folder / f"{i:06d}.png"), cv.IMREAD_UNCHANGED)[:, :, 3].astype(np.float32) / 255.0
    )


def stability(tag):
    # Register to the known handle translation. Compare changes of residual
    # only where true opacity at both instants differs by less than 0.04.
    stats = []
    center = prev = gt = None
    for t in list(range(41)) + list(range(63, 88)):
        g = frame("alphaTruth", t)
        b = frame("alpha" + tag, t)
        c = (263 + 3.7 * t, 244 + 23 * sin(t * 0.147))
        if t != 63 and center is not None:
            warp = np.float32([[1, 0, c[0] - center[0]], [0, 1, c[1] - center[1]]])
            warp_prev = lambda a: cv.warpAffine(a, warp, (960, 540), flags=cv.INTER_LINEAR)
            diff = np.abs((b - g) - warp_prev(prev))
            ring = cv.dilate(np.uint8(g > 0.01), np.ones((5, 5), "uint8")) > 0
            steady = (np.abs(g - warp_prev(gt)) < 0.04) & (g < 0.99) & ring
            stats.append(float(diff[steady].mean()))
        prev = b - g
        center = c
        gt = g
    print("steady |delta residual|", tag, round(np.mean(stats), 5), len(stats))


# Manually marked on camera frames, not on model outputs. Omit the key.
upper = {
    81: [[805, 421], [815, 421], [828, 427], [852, 440], [873, 453]],
    83: [[787, 428], [795, 424], [801, 424], [813, 429], [842, 444], [863, 457]],
    85: [[788, 425], [801, 426], [810, 429], [826, 439], [842, 448], [859, 460]],
    86: [[777, 423], [785, 424], [800, 432], [821, 443], [840, 454], [852, 463]],
    87: [[752, 413], [760, 410], [769, 412], [790, 423], [815, 436], [838, 450]],
    88: [[751, 409], [758, 407], [766, 410], [786, 420], [814, 435], [833, 447]],
}


def measure(tag):
    result = []
    for t, points in upper.items():
        a = frame("wing" + tag, t)
        x, y = np.array(points).T
        xx = np.arange(x[0], x[-1] + 1)
        yy = np.rint(np.interp(xx, x, y)).astype(int)
        # 3px tolerance on tiny blurred lines, and noise on either side.
        center = a[yy[:, None] + np.arange(-3, 4), xx[:, None]].max(axis=1)
        noise = a[yy[:, None] + np.r_[-11:-5, 6:12], xx[:, None]].mean()
        result.append([t, round(float((center > 0.12).mean()), 3), round(float(noise), 3)])
    print(tag, "supported,spill", result, "mean", np.round(np.mean(result, axis=0)[1:], 3))
    return result


if __name__ == "__main__":
    for tag in sys.argv[1:]:
        if (p / ("alpha" + tag)).exists():
            stability(tag)
        if (p / ("wing" + tag)).exists():
            measure(tag)
