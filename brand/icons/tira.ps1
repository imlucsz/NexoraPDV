# Recorta da tira de 24 quadros os 5 usados no aplicativo, na ordem
# [22, 23, 0, 1, 2] — o quadro do meio (índice 2) é a pose de descanso.
param([string]$Src, [string]$Dst)
Add-Type -AssemblyName System.Drawing
$t = 96; $ordem = 22, 23, 0, 1, 2
$s = [System.Drawing.Bitmap]::FromFile($Src)
$d = New-Object System.Drawing.Bitmap ($t * $ordem.Count), $t, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$g = [System.Drawing.Graphics]::FromImage($d)
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::NearestNeighbor
$g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::Half
for ($i = 0; $i -lt $ordem.Count; $i++) {
  $g.DrawImage($s, (New-Object System.Drawing.Rectangle ($i * $t), 0, $t, $t), (New-Object System.Drawing.Rectangle ($ordem[$i] * $t), 0, $t, $t), [System.Drawing.GraphicsUnit]::Pixel)
}
$g.Dispose(); $s.Dispose(); $d.Save($Dst, [System.Drawing.Imaging.ImageFormat]::Png); $d.Dispose()
