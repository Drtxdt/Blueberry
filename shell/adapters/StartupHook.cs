using System;
using System.Net.Sockets;
using System.Threading;
using System.Threading.Tasks;

// Loaded by the runtime in the private Linux pwsh editor before profiles
// and modules. Do not reference PSReadLine here. It is not loaded yet.
internal static class StartupHook
{
    public static void Initialize()
    {
        Environment.SetEnvironmentVariable("DOTNET_STARTUP_HOOKS", null);
        Environment.SetEnvironmentVariable("DOTNET_TieredPGO", null);
        Environment.SetEnvironmentVariable("DOTNET_TC_CallCountingDelayMs", null);
        Environment.SetEnvironmentVariable("DOTNET_TC_CallCountThreshold", null);
        string? endpoint = Environment.GetEnvironmentVariable("BLUEBERRY_EDITOR_SOCKET");
        if (!string.IsNullOrEmpty(endpoint))
            pending = Task.Run(() => Connect(endpoint));
    }

    // Rust is already listening before launching pwsh. Establish only the
    // transport while ConsoleHost starts up. No profile, command metadata
    // or editor state crosses it until registration on the editor thread.
    static Task<(string Path, NetworkStream Stream)>? pending;

    static (string, NetworkStream) Connect(string endpoint)
    {
        var socket = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
        try
        {
            socket.Connect(new UnixDomainSocketEndPoint(endpoint));
            socket.SendTimeout = 40;
            return (endpoint, new NetworkStream(socket, ownsSocket: true));
        }
        catch
        {
            socket.Dispose();
            throw;
        }
    }

    internal static NetworkStream Take(string endpoint)
    {
        var task = Interlocked.Exchange(ref pending, null);
        if (task != null)
        {
            try
            {
                var prepared = task.GetAwaiter().GetResult();
                if (prepared.Path == endpoint) return prepared.Stream;
                prepared.Stream.Dispose();
            }
            catch (SocketException) { } // Retry once on the normal path.
        }
        // A profile may change the endpoint, or user runtime options may
        // have prevented installing this hook altogether.
        return Connect(endpoint).Item2;
    }

    internal static void Discard()
    {
        var task = Interlocked.Exchange(ref pending, null);
        if (task == null) return;
        try { task.GetAwaiter().GetResult().Stream.Dispose(); }
        catch (Exception) { } // Preserve the original initialization error.
    }
}
