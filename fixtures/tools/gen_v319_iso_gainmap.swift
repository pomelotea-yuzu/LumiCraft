import AppKit
import CoreImage
import ImageIO
import Foundation

let destination = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let linear = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)!
let srgb = CGColorSpace(name: CGColorSpace.sRGB)!
let rect = CGRect(x: 0, y: 0, width: 120, height: 66)
func staircase(_ values: [CGFloat]) -> CIImage {
    var result = CIImage.empty()
    for (index, value) in values.enumerated() {
        let strip = CGRect(x: index * 30, y: 0, width: 30, height: 66)
        let color = CIColor(red:value, green:value, blue:value, alpha:1, colorSpace:linear)!
        result = CIImage(color:color).cropped(to:strip).composited(over:result)
    }
    return result.cropped(to:rect)
}
let base = staircase([0.25, 0.6, 0.75, 0.9])
let hdr = staircase([0.25, 1.15, 2.0, 3.5])
let context = CIContext()
let options: [CIImageRepresentationOption: Any] = [.hdrImage: hdr]
for ext in ["jpg", "heic"] {
    let url = destination.appendingPathComponent("iso-staircase.\(ext)")
    if ext == "jpg" {
        try context.writeJPEGRepresentation(of:base, to:url, colorSpace:srgb, options:options)
    } else {
        try context.writeHEIFRepresentation(of:base, to:url, format:.RGBA8, colorSpace:srgb, options:options)
    }
    let source = CGImageSourceCreateWithURL(url as CFURL,nil)!
    let index = ext == "heic" ? CGImageSourceGetPrimaryImageIndex(source) : 0
    let iso = CGImageSourceCopyAuxiliaryDataInfoAtIndex(source,index,kCGImageAuxiliaryDataTypeISOGainMap)
    let apple = CGImageSourceCopyAuxiliaryDataInfoAtIndex(source,index,kCGImageAuxiliaryDataTypeHDRGainMap)
    print("\(ext) ISO=\(iso != nil) Apple=\(apple != nil)")
    let full = CIImage(contentsOf:url,options:[.expandToHDR:true])!
    var output = [Float](repeating:0,count:4)
    for x in [15,45,75,105] {
        context.render(full, toBitmap:&output, rowBytes:16, bounds:CGRect(x:x,y:33,width:1,height:1), format:.RGBAf, colorSpace:linear)
        print(x,output[0])
    }
}
