import lldb

STOPS = {
    "StoragePartitionImpl::Initialize": "a storage set is made",
    "DOMStorageContextWrapper::MaybeBindLocalStorageControl": "the page storage is asked for",
    "DOMStorageContextWrapper::OnLocalStorageDisconnected": "the page storage lost its connection",
    "StorageServiceImpl::BindLocalStorageControl": "a store is opened for a folder",
    "StorageServiceImpl::StorageServiceImpl": "a storage service is made",
    "RunInProcessStorageService": "a storage service is started",
    "StoragePartitionImpl::~StoragePartitionImpl": "a storage set is dropped",
}
NAMES = {}


def show(frame, location, extra, internal):
    thread = frame.GetThread()
    print("#### %s (%s, thread %s)" % (NAMES[location.GetBreakpoint().GetID()], frame.GetFunctionName(), thread.GetName() or thread.GetIndexID()), flush=True)
    for i in range(min(thread.GetNumFrames(), 40)):
        print("  %2d %s" % (i, (thread.GetFrameAtIndex(i).GetFunctionName() or "?")[:170]), flush=True)
    return False


def loaded(frame, location, extra, internal):
    target = frame.GetThread().GetProcess().GetTarget()
    for module in target.module_iter():
        if module.GetFileSpec().GetFilename() == "Chromium Framework":
            print("## engine loaded, %d names, symbols from %s" % (module.GetNumSymbols(), module.GetSymbolFileSpec()), flush=True)
            for name, meaning in STOPS.items():
                found = [s for s in module if name in (s.GetName() or "") and s.GetType() == lldb.eSymbolTypeCode]
                exact = [s for s in found if (s.GetName().split("(")[0]).endswith(name)]
                for symbol in exact[:3]:
                    stop = target.BreakpointCreateByAddress(symbol.GetStartAddress().GetLoadAddress(target))
                    stop.SetScriptCallbackFunction("trace-storage.show".replace("-", "_"))
                    NAMES[stop.GetID()] = meaning
                print("## %s: %d found, %d marked" % (name, len(found), len(exact[:3])), flush=True)
            location.GetBreakpoint().SetEnabled(False)
    return False


def opening(frame, location, extra, internal):
    process = frame.GetThread().GetProcess()
    path = process.ReadCStringFromMemory(frame.FindRegister("x0").GetValueAsUnsigned(), 1024, lldb.SBError()) or ""
    if path.endswith("/Chromium Framework"):
        back = process.GetTarget().BreakpointCreateByAddress(frame.GetThread().GetFrameAtIndex(1).GetPC())
        back.SetScriptCallbackFunction("trace_storage.loaded")
        location.GetBreakpoint().SetEnabled(False)
        print("## the app opens the engine", flush=True)
    return False


def __lldb_init_module(debugger, internal):
    watch = debugger.GetSelectedTarget().BreakpointCreateByName("dlopen")
    watch.SetScriptCallbackFunction("trace_storage.opening")
    print("## watching", flush=True)
