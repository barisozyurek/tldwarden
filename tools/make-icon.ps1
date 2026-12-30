# Generates the app icon (shield and dot) from one vector geometry on a 64x64 grid:
# crates/app/assets/tldwarden.ico, each size drawn on its own, and assets/tldwarden.svg.
Add-Type -AssemblyName System.Drawing
$root = Join-Path $PSScriptRoot '..'
$out = Join-Path $root 'crates\app\assets\tldwarden.ico'
$blue = '#2563EB'
$white = '#FFFFFF'
# Left, right, top, shoulder, end of the straight sides, bottom; dot x, y and radius.
# The smallest sizes have their own values so that straight edges fall on whole pixels.
$exact = 7, 57, 4, 13, 31, 61, 32, 33, 10
$snapped = @{
    16 = 2, 14, 1, 3, 8, 15, 8, 8, 3
    20 = 2, 18, 1, 4, 10, 19, 10, 10, 3
    24 = 3, 21, 2, 5, 12, 23, 12, 12, 4
}

# The curves of "M32 4 L57 13 V31 C57 46 46 56 32 61 C18 56 7 46 7 31 V13 Z" keep their control
# points relative to the sides and the bottom.
function New-Shield($l, $r, $t, $shoulder, $side, $bottom) {
    $mid = ($l + $r) / 2
    $half = ($r - $l) / 2
    $first = $side + ($bottom - $side) * 15 / 30
    $second = $side + ($bottom - $side) * 25 / 30
    $inset = $half * 11 / 25
    $path = [Drawing.Drawing2D.GraphicsPath]::new()
    $path.AddLine([single]$mid, [single]$t, [single]$r, [single]$shoulder)
    $path.AddLine([single]$r, [single]$shoulder, [single]$r, [single]$side)
    $path.AddBezier([single]$r, [single]$side, [single]$r, [single]$first, [single]($r - $inset), [single]$second, [single]$mid, [single]$bottom)
    $path.AddBezier([single]$mid, [single]$bottom, [single]($l + $inset), [single]$second, [single]$l, [single]$first, [single]$l, [single]$side)
    $path.AddLine([single]$l, [single]$side, [single]$l, [single]$shoulder)
    $path.CloseFigure()
    $path
}

$svg = @"
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">
  <path fill="$blue" d="M32 4 L57 13 V31 C57 46 46 56 32 61 C18 56 7 46 7 31 V13 Z"/>
  <circle fill="$white" cx="32" cy="33" r="10"/>
</svg>
"@
New-Item (Join-Path $root 'assets') -ItemType Directory -Force | Out-Null
[IO.File]::WriteAllText((Join-Path $root 'assets\tldwarden.svg'), ($svg -replace "`r", '') + "`n")

$images = foreach ($s in 16, 20, 24, 32, 40, 48, 64, 128, 256) {
    $bmp = [Drawing.Bitmap]::new($s, $s, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.PixelOffsetMode = 'HighQuality'
    $v = if ($snapped.ContainsKey($s)) { $snapped[$s] } else { $exact | ForEach-Object { $_ * $s / 64 } }
    $g.FillPath([Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml($blue)), (New-Shield $v[0] $v[1] $v[2] $v[3] $v[4] $v[5]))
    $g.FillEllipse([Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml($white)), [single]($v[6] - $v[8]), [single]($v[7] - $v[8]), [single](2 * $v[8]), [single](2 * $v[8]))
    $g.Dispose()
    $ms = [IO.MemoryStream]::new()
    if ($s -eq 256) {
        $bmp.Save($ms, [Drawing.Imaging.ImageFormat]::Png)
    } else {
        # 32-bit DIB: header, bottom-up BGRA rows, then an empty AND mask.
        $w = [IO.BinaryWriter]::new($ms)
        $w.Write([int]40); $w.Write([int]$s); $w.Write([int]($s * 2)); $w.Write([int16]1); $w.Write([int16]32)
        foreach ($i in 1..6) { $w.Write([int]0) }
        for ($y = $s - 1; $y -ge 0; $y--) { for ($x = 0; $x -lt $s; $x++) { $w.Write([int]$bmp.GetPixel($x, $y).ToArgb()) } }
        $w.Write([byte[]]::new([math]::Floor(($s + 31) / 32) * 4 * $s))
    }
    $bmp.Dispose()
    [pscustomobject]@{ Size = $s; Data = $ms.ToArray() }
}
$file = [IO.MemoryStream]::new()
$w = [IO.BinaryWriter]::new($file)
$w.Write([int16]0); $w.Write([int16]1); $w.Write([int16]$images.Count)
$offset = 6 + 16 * $images.Count
foreach ($i in $images) {
    $w.Write([byte]($i.Size % 256)); $w.Write([byte]($i.Size % 256)); $w.Write([int16]0)
    $w.Write([int16]1); $w.Write([int16]32); $w.Write([int]$i.Data.Length); $w.Write([int]$offset)
    $offset += $i.Data.Length
}
foreach ($i in $images) { $w.Write($i.Data) }
[IO.File]::WriteAllBytes($out, $file.ToArray())
