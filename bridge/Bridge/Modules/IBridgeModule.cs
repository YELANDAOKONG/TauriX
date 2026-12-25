using Bridge;

namespace Bridge.Modules;

public interface IBridgeModule
{
    void Register(BridgeRouter router);
}
