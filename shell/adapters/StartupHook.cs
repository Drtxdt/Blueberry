using System;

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
    }
}
