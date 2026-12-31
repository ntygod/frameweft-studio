# 三秒实拍 · 改机车号

打开 [train.mp4](train.mp4)，看车头靠近白色 **GMO** 的五位数字。原来的 **31042** 就印在机车上。试着先改中间的 0，再改旁边的 4。第二次操作应该保住第一次写的 8。

## 用 Studio 接着改

1. 选「打开工程」，载入 [31042.fw](31042.fw)。到第 45 帧。已有的字层保留原片外观，参考帧、四角、号码和时段由人确认。
2. 双击车号，在「修复范围」里选择「按原字位替换 · 单行等字数」。点第三位 **0**，输入 **8**。点「应用修改」或按 Ctrl+Enter。可打开 [31842.fw](31842.fw) 对照。
3. 再次双击号码，只把第四位 **4** 改成 **5**。应用后应该得到 [31852](31852.fw)。用 Ctrl+Z 退回 31842。要保留自己的修改，按 Ctrl+Shift+S 另存。
4. 看第 14、15、69、70 帧。练习只允许在第 15 到 69 帧改字，前后应显示原号。这个短区间用于检查首尾边界，播放时数字会切回原文。

小号文字会提示平面边缘余量不足。点画布上方的「原片」「上稿」「草稿」比较字的上下沿，尤其留意 8 和 5 的笔画。字位外没有变化仍需检查字位内的笔画质量。

## 从视频重新开始

在仓库根目录或本地开发包的根目录运行。把 `$fw` 指向编译好的 Windows 版命令行程序。Python 3.11 或更高版本即可，脚本只用标准库和随附客户端。

```powershell
$fw = (Resolve-Path .\fw.exe).Path
python tests/field_prints.py $fw
```

[脚本](../../tests/field_prints.py)只读取视频和[输入记录](../../tests/field_prints.json)的 `train` 项，不加载这三个对照工程。结果保存在输出所列的新目录下。先保留原画建层，再按字位写入两次。打开 `train/measurements.json` 看每次编辑的变化帧数、字位外变化与不可见区段。计数使用编码前的 RGB 合成帧。

第 45 帧手定的四角是 (453, 257)、(515, 259)、(512, 286)、(450, 283)。按左上、右上、右下、左下排列，命令里换算为相对坐标。使用 `projected: true` 和 `manual: true` 固定参考帧四角，其余帧通过跟踪求得。量尺沿上稿的正视平面变化，宽 62。两次允许的横向字窗依次为 [22,35) 和 [35,48)，都在测量前确定。字号、字形与色差还要靠人查看。

## 片源

Projjalm 于 2025 年 1 月 7 日拍摄的 [A WAG-9 changing track at Dum Dum Junction](https://commons.wikimedia.org/wiki/File:A_WAG-9_changing_track_at_Dum_Dum_Junction.webm)，按 [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/) 提供。原始 WebM 的 SHA-256 为 `138a6b27880755acf14b817e12f8c2bd473a2be35a4e4fbee22a5eef0e763916`。车号修改仅供剪辑练习。

随附 MP4 取原视频第 165–254 帧，裁到 960 × 540，左上角为 (456,216)，保持像素比例，没有缩放或重画数字。30 帧/秒，90 帧，无音轨。裁切与压制等效命令如下，编码器版本与元数据会影响文件的散列。

```powershell
ffmpeg -i wag.webm -map 0:v:0 -an -sn -dn -vf "trim=start_frame=165:end_frame=255,crop=960:540:456:216,setpts=N/(30*TB)" -r 30 -fps_mode cfr -c:v libx264 -preset slow -crf 15 -pix_fmt yuv420p -g 30 -colorspace bt470bg -color_range tv -movflags +faststart train-local.mp4
```

要复查未裁切的原片，按[实拍说明](../../docs/Field.md#六段原片上的第二次改字)传入原始 WebM。片段与原片使用不同的帧号和几何，结果分别记录。

