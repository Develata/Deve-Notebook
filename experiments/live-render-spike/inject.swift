// Attended, PID-targeted driver only. Abort on loss of foreground ownership.
import AppKit
import CoreGraphics

guard CommandLine.arguments.count == 3,
      let pid = Int32(CommandLine.arguments[1]),
      let app = NSRunningApplication(processIdentifier: pid),
      app.executableURL?.lastPathComponent == "live-render-spike",
      let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                             kCGNullWindowID) as? [[String:Any]],
      let window = info.first(where: { ($0[kCGWindowOwnerPID as String] as? Int32) == pid &&
                                       ($0[kCGWindowLayer as String] as? Int) == 0 }),
      let bounds = window[kCGWindowBounds as String] as? NSDictionary,
      let frame = CGRect(dictionaryRepresentation: bounds),
      CGPreflightPostEventAccess() else { fatalError("BLOCKED target or event permission") }
let typing = CommandLine.arguments[2] == "T1"
for _ in 0..<120 {
    guard !app.isTerminated, NSWorkspace.shared.frontmostApplication?.processIdentifier == pid
          else { fatalError("BLOCKED lost focus") }
    if typing {
        for down in [true, false] {
            let key = CGEvent(keyboardEventSource: nil, virtualKey: 7, keyDown: down)!
            key.flags = []
            key.postToPid(pid)
        }
    } else {
        let wheel = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1,
                            wheel1: -72, wheel2: 0, wheel3: 0)!
        wheel.location = CGPoint(x: frame.midX, y: frame.midY)
        wheel.postToPid(pid)
    }
    Thread.sleep(forTimeInterval: 0.040)
}
