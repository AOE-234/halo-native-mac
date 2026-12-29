// Who covers the screen, from macOS's list of windows: numbers, places and owners. No pictures and no window titles.
//   look once                 the screens, the app in front, questions of macOS, connected controllers
//   look track FILE           says on standard input: "ours PID PID ...", "on WORD", "off". While on it writes a line to
//                             FILE whenever the answer to "what covers the main screen, and what lies above that" changes.
import AppKit
import IOKit.hid

func now() -> Int { Int(Date().timeIntervalSince1970 * 1000) }
struct Win { let id: Int, pid: Int32, layer: Int, box: CGRect, alpha: Double, owner: String }
func windows() -> [Win] {
  (CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []).compactMap { w in
    guard let id = w[kCGWindowNumber as String] as? Int, let p = w[kCGWindowOwnerPID as String] as? Int32,
      let l = w[kCGWindowLayer as String] as? Int, let b = w[kCGWindowBounds as String] as? NSDictionary,
      let box = CGRect(dictionaryRepresentation: b) else { return nil }
    return Win(id: id, pid: p, layer: l, box: box, alpha: w[kCGWindowAlpha as String] as? Double ?? 1,
      owner: w[kCGWindowOwnerName as String] as? String ?? "?")
  }
}
let asking = ["UserNotificationCenter", "CoreServicesUIAgent", "SecurityAgent", "universalAccessAuthWarn", "coreautha"]

func once() {
  var n: UInt32 = 0
  CGGetActiveDisplayList(0, nil, &n)
  var ids = [CGDirectDisplayID](repeating: 0, count: Int(n))
  CGGetActiveDisplayList(n, &ids, &n)
  for d in ids {
    let m = CGDisplayCopyDisplayMode(d), s = NSScreen.screens.first { ($0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value == d }
    print("screen", d, CGDisplayIsBuiltin(d) != 0 ? "builtin" : "external", CGDisplayIsAsleep(d) != 0 ? "asleep" : "on",
      m?.pixelWidth ?? 0, m?.pixelHeight ?? 0, m?.refreshRate ?? 0, "strip", s?.safeAreaInsets.top ?? 0, "name", s?.localizedName ?? "?")
  }
  if let f = NSWorkspace.shared.frontmostApplication { print("front", f.processIdentifier, f.localizedName ?? "?") }
  let all = windows(), whole = CGDisplayBounds(CGMainDisplayID())
  for w in all where asking.contains(w.owner) { print("question", w.owner) }
  // The desktop, the Dock and the like are always as large as the screen.
  let macs = ["Dock", "Finder", "Window Server", "Wallpaper", "WindowManager", "Notification Center", "Control Center", "loginwindow"]
  for w in all where w.box == whole && w.layer >= 0 && w.alpha > 0.01 && !macs.contains(w.owner) { print("full", w.owner, "layer", w.layer) }
  // Joysticks, gamepads and wheels, but not a mouse or keyboard that also says it is one.
  let hid = IOHIDManagerCreate(kCFAllocatorDefault, IOOptionBits(kIOHIDOptionsTypeNone))
  IOHIDManagerSetDeviceMatching(hid, nil)
  let devices = (IOHIDManagerCopyDevices(hid) as? Set<IOHIDDevice>) ?? []
  func name(_ d: IOHIDDevice) -> String { IOHIDDeviceGetProperty(d, kIOHIDProductKey as CFString) as? String ?? "?" }
  func use(_ d: IOHIDDevice, _ u: Int) -> Bool { IOHIDDeviceConformsTo(d, 1, UInt32(u)) }
  let desk = Set(devices.filter { use($0, 2) || use($0, 6) }.map(name))
  for d in devices where (use(d, 4) || use(d, 5) || use(d, 8)) && !desk.contains(name(d)) { print("controller", name(d)) }
}

func track(_ file: String) {
  FileManager.default.createFile(atPath: file, contents: nil)
  guard let out = FileHandle(forWritingAtPath: file) else { exit(2) }
  func write(_ s: String) { out.write(Data("\(now()) \(s)\n".utf8)) }
  let lock = NSLock()
  var ours = Set<Int32>(), on = false, last = ""
  Thread.detachNewThread {
    while let line = readLine() {
      let words = line.split(separator: " ").map(String.init)
      lock.lock()
      switch words.first {
      case "ours": ours = Set(words.dropFirst().compactMap(Int32.init))
      case "on": (on, last) = (true, ""); write("== \(words.dropFirst().joined(separator: " "))")
      case "off": on = false; write("== off")
      default: break
      }
      lock.unlock()
    }
    exit(0)
  }
  while true {
    lock.lock()
    let (going, mine) = (on, ours)
    lock.unlock()
    if going {
      let screen = CGDisplayBounds(CGMainDisplayID())
      let all = windows().filter { $0.alpha > 0.01 && $0.box.intersects(screen) }
      // A window of a full-screen Space leaves out the strip beside a MacBook's camera.
      let covers = all.firstIndex { mine.contains($0.pid) && $0.box.minX <= screen.minX && $0.box.maxX >= screen.maxX && $0.box.minY <= screen.minY + 40 && $0.box.maxY >= screen.maxY }
      let above = all[..<(covers ?? all.count)].filter { !mine.contains($0.pid) && $0.owner != "Window Server" }
      let also = Set(all.filter { mine.contains($0.pid) }.map { "\($0.pid):\($0.id)" }).sorted().joined(separator: ",")
      let said = covers.map { "covered by \(all[$0].pid) window \(all[$0].id) layer \(all[$0].layer)" } ?? "NOT COVERED"
      let line = "\(said); above it: \(covers == nil ? "-" : Set(above.map { "\($0.owner)/\($0.layer)" }).sorted().joined(separator: ",")); ours: \(also)"
      if line != last { last = line; write(line) }
    }
    usleep(going ? 4000 : 50000)
  }
}
let words = CommandLine.arguments
switch words.dropFirst().first {
case "once": once()
case "track" where words.count == 3: track(words[2])
default: print("usage: look once | track FILE"); exit(2)
}
