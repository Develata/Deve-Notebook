// Foundation only. Check both units at each scalar boundary, including the
// position inside e + combining acute. Never interpret half a surrogate.
import Foundation

let sample = "中a😀be\u{301}文\na😀be\u{301}中"
let source = sample as NSString
let selection = source.range(of: "a😀be\u{301}中", options: .literal)
precondition(selection == NSRange(location: 9, length: 7))
print("host Foundation fixture only; no IME callbacks")
print("scalar UTF16 UTF8 grapheme_boundary")
var utf16 = 0
var bytes = 0
for (i, scalar) in sample.unicodeScalars.enumerated() {
    let prefix = source.substring(to: utf16)
    precondition(prefix.utf8.count == bytes)
    let boundary = source.rangeOfComposedCharacterSequence(at: utf16).location == utf16
    print(i, utf16, bytes, boundary)
    utf16 += scalar.utf16.count
    bytes += scalar.utf8.count
}
print(sample.unicodeScalars.count, utf16, bytes, true)
let start = source.substring(to: selection.location).utf8.count
let end = source.substring(to: NSMaxRange(selection)).utf8.count
precondition(start == 16 && end == 28)
print("UTF16", selection, "UTF8", start, end)
