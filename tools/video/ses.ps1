# Reads metin.json and writes one WAV per line with the voices already on this PC (nothing leaves the machine):
# Turkish with the OneCore voice "Tolga", English with the desktop voice "Zira".
param([Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
$lines = Get-Content -Raw -Encoding UTF8 (Join-Path $PSScriptRoot 'metin.json') | ConvertFrom-Json
New-Item -ItemType Directory -Force $Out | Out-Null

Add-Type -AssemblyName System.Runtime.WindowsRuntime
[void][Windows.Media.SpeechSynthesis.SpeechSynthesizer, Windows.Media.SpeechSynthesis, ContentType = WindowsRuntime]
[void][Windows.Media.SpeechSynthesis.SpeechSynthesisStream, Windows.Media.SpeechSynthesis, ContentType = WindowsRuntime]
$asTask = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' } | Select-Object -First 1
$tr = New-Object Windows.Media.SpeechSynthesis.SpeechSynthesizer
$tr.Voice = [Windows.Media.SpeechSynthesis.SpeechSynthesizer]::AllVoices | Where-Object { $_.Language -eq 'tr-TR' } | Select-Object -First 1
$tr.Options.SpeakingRate = 1.06
for ($i = 0; $i -lt $lines.tr.Count; $i++) {
    $task = $asTask.MakeGenericMethod([Windows.Media.SpeechSynthesis.SpeechSynthesisStream]).Invoke($null, @($tr.SynthesizeTextToStreamAsync($lines.tr[$i])))
    $task.Wait()
    $in = [System.IO.WindowsRuntimeStreamExtensions]::AsStreamForRead($task.Result)
    $file = [System.IO.File]::Create((Join-Path $Out "tr$i.wav"))
    $in.CopyTo($file); $file.Close(); $in.Close()
}

Add-Type -AssemblyName System.Speech
$en = New-Object System.Speech.Synthesis.SpeechSynthesizer
$en.SelectVoice('Microsoft Zira Desktop')
$en.Rate = 1
for ($i = 0; $i -lt $lines.en.Count; $i++) {
    $en.SetOutputToWaveFile((Join-Path $Out "en$i.wav"))
    $en.Speak($lines.en[$i])
}
$en.Dispose()
