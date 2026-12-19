$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$env:BLUEBERRY_TOKEN = 'pipe-deadline-test'
$env:BLUEBERRY_DIRECT_PIPE = '1'
$savedOut = [Console]::Out
[Console]::SetOut([IO.StringWriter]::new())
try { . (Join-Path $PSScriptRoot '../shell/integration.ps1') }
finally { [Console]::SetOut($savedOut) }

# Model a cold method binding / scheduler pause before the operating-system
# operation starts. The pipe and its payload are real, not mocked task results.
Add-Type -TypeDefinition @'
using System;
using System.IO.Pipes;
using System.Threading;
using System.Threading.Tasks;
public sealed class DelayedPipe : IDisposable {
    readonly NamedPipeClientStream stream;
    public bool HoldCompletion;
    public bool CancelWrite;
    public DelayedPipe(NamedPipeClientStream stream) { this.stream = stream; }
    public bool IsConnected { get { return stream.IsConnected; } }
    public bool IsMessageComplete { get { return stream.IsMessageComplete; } }
    public Task<int> ReadAsync(byte[] bytes, int offset, int count, CancellationToken token) {
        if (HoldCompletion) {
            var pending = stream.ReadAsync(bytes, offset, count, token);
            if (!pending.Wait(2000)) throw new TimeoutException();
            return CompleteOnCancellation(token, pending.Result, false);
        }
        Thread.Sleep(100);
        return stream.ReadAsync(bytes, offset, count, token);
    }
    public Task WriteAsync(byte[] bytes, int offset, int count, CancellationToken token) {
        if (CancelWrite) return CompleteOnCancellation(token, 0, true);
        if (HoldCompletion) {
            if (!stream.WriteAsync(bytes, offset, count, token).Wait(2000)) throw new TimeoutException();
            return CompleteOnCancellation(token, count, false);
        }
        Thread.Sleep(100);
        return stream.WriteAsync(bytes, offset, count, token);
    }
    // Publish the outcome at exactly the cancellation boundary, without a
    // race between timers. Successful cases already crossed the real pipe.
    static Task<int> CompleteOnCancellation(CancellationToken token, int count, bool cancel) {
        var result = new TaskCompletionSource<int>();
        token.Register(() => {
            if (cancel) result.SetCanceled(); else result.SetResult(count);
        });
        return result.Task;
    }
    public void Dispose() { stream.Dispose(); }
}
'@

foreach ($case in @('read-ready', 'write-ready', 'read-empty', 'read-completed', 'write-completed',
                    'write-canceled', 'direct-canceled')) {
    $name = 'blueberry-deadline-' + [Guid]::NewGuid().ToString('N')
    $server = [IO.Pipes.NamedPipeServerStream]::new($name, [IO.Pipes.PipeDirection]::InOut, 1,
        [IO.Pipes.PipeTransmissionMode]::Message, [IO.Pipes.PipeOptions]::Asynchronous, 4096, 4096)
    $client = [IO.Pipes.NamedPipeClientStream]::new('.', $name, [IO.Pipes.PipeDirection]::InOut,
        [IO.Pipes.PipeOptions]::Asynchronous)
    try {
        $connect = $server.WaitForConnectionAsync()
        $client.Connect(2000)
        $connect.GetAwaiter().GetResult() | Out-Null
        $client.ReadMode = [IO.Pipes.PipeTransmissionMode]::Message
        $script:BLUEBERRY_PIPE_STREAM = [DelayedPipe]::new($client)
        $script:BLUEBERRY_PIPE_ENABLED = $true
        $script:BLUEBERRY_PIPE_SEND_DISABLED = $false
        $script:BLUEBERRY_PIPE_STREAM.HoldCompletion = $case.EndsWith('-completed')
        if ($case -in 'read-ready', 'read-completed') {
            $bytes = [Text.Encoding]::UTF8.GetBytes('{"value":42}')
            $ready = $server.WriteAsync($bytes, 0, $bytes.Length)
            $result = Read-BlueberryPipeJson
            $value = $script:BLUEBERRY_JsonElement::new()
            if ($null -eq $result -or -not $result.TryGetProperty('value', [ref]$value) -or
                (Convert-BlueberryJsonElementValue $value) -ne 42) {
                throw "Lost a completed read during $case"
            }
            $ready.GetAwaiter().GetResult() | Out-Null
        } elseif ($case -in 'write-ready', 'write-completed') {
            $buffer = [byte[]]::new(4096)
            $pending = $server.ReadAsync($buffer, 0, $buffer.Length)
            $capture = [IO.StringWriter]::new()
            [Console]::SetOut($capture)
            try {
                if ($case -eq 'write-completed') { $env:BLUEBERRY_DIRECT_PIPE = '0' }
                Send-BlueberryEvent -Event 'test'
            } finally {
                [Console]::SetOut($savedOut)
                $env:BLUEBERRY_DIRECT_PIPE = '1'
            }
            if (-not $pending.Wait(2000)) { throw 'Pipe write never arrived' }
            if (-not $script:BLUEBERRY_PIPE_ENABLED -or $script:BLUEBERRY_PIPE_SEND_DISABLED) {
                throw "Closed a writable pipe during $case"
            }
            $envelope = [Text.Encoding]::UTF8.GetString($buffer,0,$pending.Result) | ConvertFrom-Json
            if ($envelope.payload.event -ne 'test') { throw 'Pipe payload changed' }
            if ($case -eq 'write-completed') {
                $barrier = ConvertTo-BlueberryFrame -Token $script:BLUEBERRY_TOKEN -Payload ([ordered]@{
                    event = 'pipe'
                    sequence = $envelope.sequence
                })
                if ($capture.ToString() -cne $barrier) { throw 'Expected only the matched sequence barrier' }
            } elseif ($capture.ToString()) { throw 'Direct mode must never emit OSC' }
        } elseif ($case -eq 'write-canceled') {
            # An accepted edit can already be waiting in the other direction
            # when an unrelated shell event times out.
            $bytes = [Text.Encoding]::UTF8.GetBytes('{"kind":"edit","payload":{"id":"7","text":"git"}}')
            if (-not $server.WriteAsync($bytes, 0, $bytes.Length).Wait(2000)) { throw 'Cannot queue edit' }
            $script:BLUEBERRY_PIPE_STREAM.CancelWrite = $true
            $env:BLUEBERRY_DIRECT_PIPE = '0'
            $capture = [IO.StringWriter]::new()
            [Console]::SetOut($capture)
            try {
                Send-BlueberryEvent -Event 'buffer'
                $script:BLUEBERRY_PIPE_STREAM.CancelWrite = $false
                Send-BlueberryEvent -Event 'prompt_end'
            } finally {
                [Console]::SetOut($savedOut)
                $env:BLUEBERRY_DIRECT_PIPE = '1'
            }
            $wire = $capture.ToString()
            if ($wire -notmatch '"transport":"osc"' -or $wire -notmatch '"request_transport":"pipe"') {
                throw 'Missing transport downgrade report'
            }
            foreach ($eventName in 'buffer', 'prompt_end') {
                if ([regex]::Matches($wire, ('"event":"' + $eventName + '"')).Count -ne 1) {
                    throw "Expected exactly one OSC fallback for $eventName"
                }
            }
            $edit = Read-BlueberryPipeEnvelope
            if ($null -eq $edit -or $edit.kind -ne 'edit' -or ($edit.payload | ConvertFrom-Json).id -ne '7' -or
                ($edit.payload | ConvertFrom-Json).text -ne 'git') {
                throw 'Outbound cancellation discarded the inbound edit'
            }
        } elseif ($case -eq 'direct-canceled') {
            $script:BLUEBERRY_PIPE_STREAM.CancelWrite = $true
            $capture = [IO.StringWriter]::new()
            [Console]::SetOut($capture)
            try { Send-BlueberryEvent -Event 'buffer' }
            finally { [Console]::SetOut($savedOut) }
            if ($capture.ToString() -or $script:BLUEBERRY_PIPE_ENABLED) {
                throw 'Canceled direct transport must close without writing to the terminal'
            }
        } else {
            $timer = [Diagnostics.Stopwatch]::StartNew()
            $result = Read-BlueberryPipeJson
            if ($null -ne $result -or $script:BLUEBERRY_PIPE_ENABLED -or $timer.ElapsedMilliseconds -gt 2000) {
                throw 'Empty pipe did not cancel and disconnect within the bound'
            }
        }
        Write-Output "$case passed"
    } finally {
        $client.Dispose()
        $server.Dispose()
    }
}
