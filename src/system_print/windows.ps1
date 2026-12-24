$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

$storageType = [Windows.Storage.StorageFile, Windows.Storage, ContentType=WindowsRuntime]
$pdfType = [Windows.Data.Pdf.PdfDocument, Windows.Data.Pdf, ContentType=WindowsRuntime]
$streamType = [Windows.Storage.Streams.InMemoryRandomAccessStream, Windows.Storage.Streams, ContentType=WindowsRuntime]
$optionsType = [Windows.Data.Pdf.PdfPageRenderOptions, Windows.Data.Pdf, ContentType=WindowsRuntime]
# Windows PowerShell uses .NET Framework. Select the exact WinRT task overloads.
$taskMethods = [System.WindowsRuntimeSystemExtensions].GetMethods() |
    Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 }
$waitOperation = $taskMethods |
    Where-Object { $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' } |
    Select-Object -First 1
$waitAction = $taskMethods |
    Where-Object { $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' } |
    Select-Object -First 1

function Wait-PrintOperation($operation, [type]$resultType) {
    $task = $waitOperation.MakeGenericMethod($resultType).Invoke($null, @($operation))
    $task.GetAwaiter().GetResult()
}

function Open-PrintPdf([string]$path) {
    $file = Wait-PrintOperation ($storageType::GetFileFromPathAsync($path)) $storageType
    Wait-PrintOperation ($pdfType::LoadFromFileAsync($file)) $pdfType
}

function New-PrintDocument($pdf, [string]$name, [string]$paper, [bool]$landscape) {
    $document = New-Object System.Drawing.Printing.PrintDocument
    $document.DocumentName = $name
    $document.PrintController = New-Object System.Drawing.Printing.StandardPrintController
    $document.PrinterSettings.MinimumPage = 1
    $document.PrinterSettings.MaximumPage = $pdf.PageCount
    $document.PrinterSettings.FromPage = 1
    $document.PrinterSettings.ToPage = $pdf.PageCount
    $document.DefaultPageSettings.Landscape = $landscape
    $size = $document.PrinterSettings.PaperSizes |
        Where-Object { $_.Kind.ToString() -eq $paper } |
        Select-Object -First 1
    if ($null -ne $size) {
        $document.DefaultPageSettings.PaperSize = $size
    }
    $document
}

function Draw-PrintPage($pdf, [int]$index, [System.Drawing.Graphics]$graphics) {
    $page = $pdf.GetPage($index)
    $buffer = $null
    $stream = $null
    $image = $null
    try {
        $buffer = [Activator]::CreateInstance($streamType)
        $options = [Activator]::CreateInstance($optionsType)
        $options.DestinationWidth = [uint32][Math]::Ceiling($page.Size.Width * 240.0 / 96.0)
        $rendering = $waitAction.Invoke($null, @($page.RenderToStreamAsync($buffer, $options)))
        $null = $rendering.GetAwaiter().GetResult()
        $stream = [System.IO.WindowsRuntimeStreamExtensions]::AsStreamForRead($buffer.GetInputStreamAt(0))
        $image = [System.Drawing.Image]::FromStream($stream)
        $bounds = $graphics.VisibleClipBounds
        if ($bounds.Width -le 0 -or $bounds.Height -le 0) {
            throw 'The selected printer has no printable area.'
        }
        $scale = [Math]::Min($bounds.Width / $image.Width, $bounds.Height / $image.Height)
        $width = $image.Width * $scale
        $height = $image.Height * $scale
        $target = [System.Drawing.RectangleF]::new(
            $bounds.Left + ($bounds.Width - $width) * 0.5,
            $bounds.Top + ($bounds.Height - $height) * 0.5,
            $width,
            $height
        )
        $graphics.InterpolationMode = 'HighQualityBicubic'
        $graphics.DrawImage($image, $target)
    } finally {
        if ($null -ne $image) { $image.Dispose() }
        if ($null -ne $stream) { $stream.Dispose() }
        if ($null -ne $buffer) { $buffer.Dispose() }
        $page.Dispose()
    }
}

function Send-PrintDocument($document, $pdf) {
    $job = @{ Page = 1; Last = [int]$pdf.PageCount; Failure = $null }
    $printer = $document.PrinterSettings
    if ($printer.PrintRange -eq [System.Drawing.Printing.PrintRange]::SomePages) {
        $job.Page = [Math]::Max(1, $printer.FromPage)
        $job.Last = [Math]::Min($job.Last, $printer.ToPage)
    }
    if ($job.Page -gt $job.Last) {
        throw 'The selected page range is outside the Network diagram.'
    }
    $document.add_PrintPage({
        param($sender, $eventArgs)
        try {
            Draw-PrintPage $pdf ($job.Page - 1) $eventArgs.Graphics
            $job.Page++
            $eventArgs.HasMorePages = $job.Page -le $job.Last
        } catch {
            $job.Failure = $_.Exception
            $eventArgs.Cancel = $true
        }
    })
    $document.Print()
    if ($null -ne $job.Failure) {
        throw $job.Failure
    }
}

if ($MyInvocation.InvocationName -ne '.') {
    try {
        $pdf = Open-PrintPdf $env:JACAPLAN_PRINT_PDF
        $document = New-PrintDocument $pdf $env:JACAPLAN_PRINT_NAME $env:JACAPLAN_PRINT_PAPER ($env:JACAPLAN_PRINT_LANDSCAPE -eq '1')
        $dialog = New-Object System.Windows.Forms.PrintDialog
        try {
            $dialog.Document = $document
            $dialog.AllowSomePages = $true
            $dialog.AllowPrintToFile = $false
            $dialog.UseEXDialog = $true
            if ($dialog.ShowDialog() -ne [System.Windows.Forms.DialogResult]::OK) {
                exit 2
            }
            Send-PrintDocument $document $pdf
        } finally {
            $dialog.Dispose()
            $document.Dispose()
        }
    } catch {
        [Console]::Error.WriteLine($_.Exception.GetBaseException().Message)
        exit 1
    }
}
