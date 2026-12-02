import Foundation
func w(_ p: String, _ s: String) throws { try Data(s.utf8).write(to: URL(fileURLWithPath: p)) }
func snap(_ dir: String, _ flag: UInt32, _ label: String) {
    let tmp = dir + "/.t", tgt = dir + "/out.png"
    try? FileManager.default.removeItem(atPath: tgt)
    try? FileManager.default.removeItem(atPath: tmp)
    try! w(tmp, "MINE"); try! w(tgt, "INTRUDER")
    errno = 0
    let rc = renamex_np(tmp, tgt, flag)
    let err = errno
    let content = (try? String(contentsOfFile: tgt, encoding: .utf8)) ?? "?"
    let tmpGone = !FileManager.default.fileExists(atPath: tmp)
    print(String(format: "%@ flag=0x%08X rc=%d errno=%d → target=%@ tmpGone=%d", label, flag, rc, err, content, tmpGone ? 1 : 0))
}
let dir = NSTemporaryDirectory() + "c03-nr2-\(getpid())"
try! FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
snap(dir, 0x00000001, "RENAME_EXCL")
snap(dir, 0x00000002, "RENAME_SWAP")
snap(dir, 0x00000000, "RENAME_NONE")
// 纯 link() 语义
let tmp = dir + "/.t2", tgt = dir + "/link.png"
try? FileManager.default.removeItem(atPath: tgt); try? FileManager.default.removeItem(atPath: tmp)
try! w(tmp, "MINE"); try! w(tgt, "INTRUDER")
errno = 0
let lr = link(tmp, tgt); let lerr = errno
print("link(): rc=\(lr) errno=\(lerr) (\(String(cString: strerror(lerr)!))) target=\((try? String(contentsOfFile: tgt, encoding: .utf8)) ?? "?")")
try? FileManager.default.removeItem(atPath: dir)
