# Render the 11 frames recorded by scripts/capture-next.py in a fresh capture directory.
# Use PowerShell 7 on Windows with FFmpeg and the fonts listed in docs/validation/next.md.
param([Parameter(Mandatory)][string]$Directory,[switch]$English)
$ErrorActionPreference="Stop"
Add-Type -AssemblyName System.Drawing
$root=(Resolve-Path -LiteralPath $Directory).Path
if (Get-ChildItem -LiteralPath $root -Force | Where-Object { $_.Name -match '^(slide-[0-9]+\.png|slides\.txt|demo\.gif)$' }) {
    throw 'Select a fresh directory containing the captured frames.'
}
$frames=Get-Content -LiteralPath (Join-Path $root 'frames.json') -Raw -Encoding utf8 |ConvertFrom-Json
if ($frames.Count -ne 11) {throw 'Incomplete recording'}
function New-DemoFont([string]$family,[float]$size,[System.Drawing.FontStyle]$style='Regular') {
    [Drawing.Font]::new($family,$size,$style,[Drawing.GraphicsUnit]::Pixel)
}
$mono=New-DemoFont 'Cascadia Mono' 18.8
$han=New-DemoFont 'Microsoft YaHei UI' 18.6
$sans=New-DemoFont 'Segoe UI' 20
$bold=New-DemoFont 'Segoe UI' 20 'Bold'
$heading=if ($English){$bold}else{New-DemoFont 'Microsoft YaHei UI' 20 'Bold'}
$symbol=New-DemoFont 'Segoe UI Symbol' 18.4
$format=[Drawing.StringFormat]::GenericTypographic.Clone()
$format.FormatFlags=[Drawing.StringFormatFlags]::NoClip
$ink=@{}
function Get-DemoBrush([string]$hex){
    if(!$ink.ContainsKey($hex)){$ink[$hex]=[Drawing.SolidBrush]::new([Drawing.ColorTranslator]::FromHtml("#$hex"))}
    $ink[$hex]
}
$prompts=if($English){
    'Start a Git subcommand','Open completions','Preview the next level','Return to the previous level','Insert the selection','Type a Docker command','Open the workbench','Choose the host port','Edit just this field','Check the preview','Back on the command line'
} else {
    '输入 Git 子命令','打开补全菜单','预览下一层选项','返回上一层','填回选中项','输入 Docker 命令','打开命令工作台','选中主机端口','编辑当前字段','核对命令预览','回到命令行，等待执行'
}
$colors='d8e4f3'
$bg='0c131f'
$W=1188
$H=536
$cx=11
$cy=28
$left=38
$plan=@()
$ends='╭╮╯╰'
for ($f=0;$f -lt $frames.Count;$f++) {
    $b=[Drawing.Bitmap]::new($W,$H)
    $g=[Drawing.Graphics]::FromImage($b)
    $g.TextRenderingHint='AntiAliasGridFit'
    $g.SmoothingMode='AntiAlias'
    $g.Clear((Get-DemoBrush $bg).Color)
    $g.FillRectangle((Get-DemoBrush '152237'),0,0,$W,68)
    $g.DrawString('Blueberry',$bold,(Get-DemoBrush 'cadfff'),36,19,$format)
    $g.DrawString('Next    /    Bash    /    WSL',$sans,(Get-DemoBrush '9db0cb'),143,19,$format)
    $caption=$prompts[$f]
    $label=if($f -eq 5){'Ctrl+C   docker run …'}else{$frames[$f][0]}
    $size=$g.MeasureString($label,$mono,600,$format)
    $capWidth=$g.MeasureString($caption,$heading,650,$format).Width
    $kbdX=$W-64-$size.Width
    $g.FillRectangle((Get-DemoBrush '264d77'),[float]$kbdX,16,[float]($size.Width+26),35)
    $g.DrawString($label,$mono,(Get-DemoBrush 'e9f4ff'),[float]($kbdX+13),21,$format)
    $g.DrawString($caption,$heading,(Get-DemoBrush 'e7effc'),[float]($kbdX-$capWidth-18),19,$format)
    $g.FillRectangle((Get-DemoBrush '69aafa'),0,66,[int](($f+1)*$W/11),2)
    $lines=([string]$frames[$f][3]).TrimEnd().Split([char]10)
    $info=$frames[$f][2].Split(' ')
    # The terminal text is copied as captured. Reserve one fixed canvas for all frames.
    $top=if ($info[0] -eq '0'){[int](68+($H-68-$lines.Length*$cy)/2)}else{87}
    $fg=$colors
    $highlight=$null
    $y=$top
    foreach($line in $lines){
        $x=$left
        foreach($tok in [regex]::Matches($line,'\x1b\[([0-9;]+)m|[^\x1b]+')){
            if($tok.Groups[1].Success){
                $sgr=$tok.Groups[1].Value.Split(';')
                if($sgr[0] -eq '39'){$fg=$colors}
                elseif($sgr[0] -eq '49'){$highlight=$null}
                else{
                    if($sgr.Length -ne 5 -or $sgr[1] -ne 2){throw "unexpected SGR"}
                    $rgb='{0:x2}{1:x2}{2:x2}' -f [int]$sgr[2],[int]$sgr[3],[int]$sgr[4]
                    if ($sgr[0] -eq '48'){$highlight=$rgb}else{$fg=$rgb}
                }
                continue
            }
            foreach($ch in $tok.Value.ToCharArray()){
                $str=[string]$ch
                $wide=([int]$ch -ge 0x3000)
                $sz=if($wide){2*$cx}else{$cx}
                if($highlight){$g.SmoothingMode='None';$g.FillRectangle((Get-DemoBrush $highlight),$x,$y,$sz,$cy);$g.SmoothingMode='AntiAlias'}
                $brush=Get-DemoBrush $fg
                if ('─│╭╮╯╰'.Contains($str)) {
                    $pen=[Drawing.Pen]::new($brush,1.55)
                    if($str -eq '─'){$g.DrawLine($pen,$x-1,$y+14,$x+11,$y+14)}
                    elseif($str -eq '│'){$g.DrawLine($pen,$x+5,$y,$x+5,$y+28)}
                    else {
                        $at=$ends.IndexOf($str)
                        $dy=if($at -lt 2){14}else{2}
                        $dx=if($at -eq 0 -or $at -eq 3){5}else{-7}
                        $g.DrawArc($pen,$x+$dx,$y+$dy,12,12,180+90*$at,90)
                        if($at -lt 2){$g.DrawLine($pen,$x+5,$y+20,$x+5,$y+28)}
                        else{$g.DrawLine($pen,$x+5,$y,$x+5,$y+8)}
                    }
                    $pen.Dispose()
                }elseif ($str -ne ' '){
                    $font=if($wide){$han}elseif ('↳↑↓→'.Contains($str)){$symbol}else{$mono}
                    $g.DrawString($str,$font,$brush,[float]$x,[float]($y+1),$format)
                }
                $x+=$sz
            }
        }
        if($x -gt $W){throw "row width $x"}
        $y+=$cy
    }
    if ($y -gt $H){throw 'clipped rows'}
    if($info[0] -eq '0'){
        $g.FillRectangle((Get-DemoBrush '92beff'),[int]($left+[int]$info[1]*$cx),[int]($top+[int]$info[2]*$cy+1),2,22)
    }
    $file=('slide-{0:d2}.png' -f $f)
    $b.Save((Join-Path $root $file),[Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose()
    $b.Dispose()
    $plan+="file $file"
    $plan+="duration "+($frames[$f][1].ToString([Globalization.CultureInfo]::InvariantCulture))
}
$plan+="file $file"
$plan|Set-Content (Join-Path $root 'slides.txt') -Encoding ascii
if (!$English) { $heading.Dispose() }
foreach ($item in @($mono,$han,$bold,$sans,$symbol,$format)+@($ink.Values)){$item.Dispose()}
& ffmpeg -hide_banner -loglevel error -threads 1 -filter_complex_threads 1 -n -f concat -safe 1 -i (Join-Path $root 'slides.txt') -filter_complex "[0:v]split[a][b];[a]palettegen=max_colors=220:stats_mode=full[p];[b][p]paletteuse=dither=none" -fps_mode vfr -loop 0 (Join-Path $root 'demo.gif')
if ($LASTEXITCODE) { throw 'Encoding failed' }
Get-Item (Join-Path $root 'demo.gif') | Select-Object Length
