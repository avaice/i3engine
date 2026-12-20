// テスト用の H.264 を作る: 合成映像 → AVAssetWriter で MP4 → AVAssetReader（VideoToolbox）で基準の YUV
// 使い方: tools/gen_testdata.sh（出力は target/testdata/）
import AVFoundation
import CoreVideo
import Foundation
import VideoToolbox

struct Config {
    let name: String
    let w: Int
    let h: Int
    let frames: Int
    let profile: String
    let bframes: Bool
    let cabac: Bool?
    let bitrate: Int
    let gop: Int
    /// VTCompressionSession で直接エンコードするときの追加設定（nil なら AVAssetWriter）
    var vt: [CFString: Any]? = nil
    var software = false
    var fade = false
    var lowLatency = false
}

let configs: [Config] = [
    Config(name: "qcif_base", w: 176, h: 144, frames: 60, profile: AVVideoProfileLevelH264BaselineAutoLevel, bframes: false, cabac: nil, bitrate: 300_000, gop: 30),
    Config(name: "qcif_base_cavlc_hi", w: 176, h: 144, frames: 40, profile: AVVideoProfileLevelH264BaselineAutoLevel, bframes: false, cabac: nil, bitrate: 2_000_000, gop: 20),
    Config(name: "qcif_main_cabac_b", w: 176, h: 144, frames: 60, profile: AVVideoProfileLevelH264MainAutoLevel, bframes: true, cabac: true, bitrate: 300_000, gop: 30),
    Config(name: "qcif_main_cavlc_b", w: 176, h: 144, frames: 60, profile: AVVideoProfileLevelH264MainAutoLevel, bframes: true, cabac: false, bitrate: 300_000, gop: 30),
    Config(name: "qcif_high_cabac_b", w: 176, h: 144, frames: 60, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: true, cabac: true, bitrate: 400_000, gop: 30),
    Config(name: "360p_base", w: 640, h: 360, frames: 90, profile: AVVideoProfileLevelH264BaselineAutoLevel, bframes: false, cabac: nil, bitrate: 1_000_000, gop: 45),
    Config(name: "360p_main_cavlc_b", w: 640, h: 360, frames: 90, profile: AVVideoProfileLevelH264MainAutoLevel, bframes: true, cabac: false, bitrate: 1_000_000, gop: 45),
    Config(name: "360p_main_cabac_b", w: 640, h: 360, frames: 90, profile: AVVideoProfileLevelH264MainAutoLevel, bframes: true, cabac: true, bitrate: 1_000_000, gop: 45),
    Config(name: "360p_high_cabac_b", w: 640, h: 360, frames: 120, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: true, cabac: true, bitrate: 1_500_000, gop: 60),
    Config(name: "360p_high_cabac_b_hi", w: 640, h: 360, frames: 60, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: true, cabac: true, bitrate: 8_000_000, gop: 30),
    Config(name: "360p_high_cabac_b_lo", w: 640, h: 360, frames: 90, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: true, cabac: true, bitrate: 200_000, gop: 90),
    Config(name: "360p_high_cavlc_b", w: 640, h: 360, frames: 60, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: true, cabac: false, bitrate: 1_500_000, gop: 30),
    Config(name: "720p_high_cabac_b", w: 1280, h: 720, frames: 60, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: true, cabac: true, bitrate: 4_000_000, gop: 30),
    Config(name: "720p_base", w: 1280, h: 720, frames: 30, profile: AVVideoProfileLevelH264BaselineAutoLevel, bframes: false, cabac: nil, bitrate: 3_000_000, gop: 30),
    Config(name: "crop_high_cabac_b", w: 638, h: 358, frames: 60, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: true, cabac: true, bitrate: 1_000_000, gop: 30),
    Config(name: "crop_main_cavlc_b", w: 638, h: 358, frames: 60, profile: AVVideoProfileLevelH264MainAutoLevel, bframes: true, cabac: false, bitrate: 1_000_000, gop: 30),
    // VTCompressionSession で直接（複数参照・LTR・複数スライス・ソフトウェアエンコーダ・フェード）
    Config(name: "vt_hw_high_ref4", w: 640, h: 360, frames: 60, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: true, cabac: true, bitrate: 1_000_000, gop: 60,
           vt: [kVTCompressionPropertyKey_ReferenceBufferCount: 4]),
    Config(name: "vt_hw_high_ltr", w: 640, h: 360, frames: 60, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: false, cabac: true, bitrate: 1_000_000, gop: 60,
           vt: [kVTCompressionPropertyKey_EnableLTR: true]),
    Config(name: "vt_hw_main_slices", w: 640, h: 360, frames: 40, profile: AVVideoProfileLevelH264MainAutoLevel, bframes: true, cabac: true, bitrate: 2_000_000, gop: 40,
           vt: [kVTCompressionPropertyKey_MaxH264SliceBytes: 1200]),
    Config(name: "vt_hw_base_slices", w: 640, h: 360, frames: 40, profile: AVVideoProfileLevelH264BaselineAutoLevel, bframes: false, cabac: nil, bitrate: 2_000_000, gop: 40,
           vt: [kVTCompressionPropertyKey_MaxH264SliceBytes: 1200]),
    Config(name: "vt_hw_high_layers", w: 640, h: 360, frames: 60, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: false, cabac: true, bitrate: 1_000_000, gop: 60,
           vt: [kVTCompressionPropertyKey_BaseLayerFrameRateFraction: 0.5]),
    Config(name: "vt_hw_high_fade", w: 640, h: 360, frames: 60, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: true, cabac: true, bitrate: 1_000_000, gop: 60,
           vt: [kVTCompressionPropertyKey_ReferenceBufferCount: 3], fade: true),
    Config(name: "vt_sw_high_b", w: 640, h: 360, frames: 60, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: true, cabac: true, bitrate: 1_000_000, gop: 60,
           vt: [:], software: true),
    Config(name: "vt_sw_main_fade", w: 640, h: 360, frames: 60, profile: AVVideoProfileLevelH264MainAutoLevel, bframes: true, cabac: true, bitrate: 800_000, gop: 60,
           vt: [kVTCompressionPropertyKey_ReferenceBufferCount: 4], software: true, fade: true),
    Config(name: "vt_sw_base", w: 640, h: 360, frames: 40, profile: AVVideoProfileLevelH264BaselineAutoLevel, bframes: false, cabac: nil, bitrate: 800_000, gop: 40,
           vt: [:], software: true),
    Config(name: "vt_sw_high_cavlc_slices", w: 640, h: 360, frames: 40, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: true, cabac: false, bitrate: 1_500_000, gop: 40,
           vt: [kVTCompressionPropertyKey_MaxH264SliceBytes: 1500], software: true),
    // 低遅延モード（LTR・スライスの大きさ指定）
    Config(name: "vt_ll_high_ltr", w: 640, h: 360, frames: 90, profile: AVVideoProfileLevelH264HighAutoLevel, bframes: false, cabac: true, bitrate: 800_000, gop: 90,
           vt: [kVTCompressionPropertyKey_EnableLTR: true, kVTCompressionPropertyKey_MaxH264SliceBytes: 1500], lowLatency: true),
    Config(name: "vt_ll_base_ltr", w: 640, h: 360, frames: 90, profile: AVVideoProfileLevelH264BaselineAutoLevel, bframes: false, cabac: nil, bitrate: 800_000, gop: 90,
           vt: [kVTCompressionPropertyKey_EnableLTR: true, kVTCompressionPropertyKey_ReferenceBufferCount: 4], fade: true, lowLatency: true),
]

// 決定的な乱数
@inline(__always) func hash(_ a: UInt32, _ b: UInt32, _ c: UInt32) -> UInt32 {
    var x = a &* 0x9E3779B1 &+ b &* 0x85EBCA6B &+ c &* 0xC2B2AE35
    x ^= x >> 15; x = x &* 0x2C1B3C6D; x ^= x >> 12; x = x &* 0x297A2D39; x ^= x >> 15
    return x
}

let sceneLen = 37

func fillFrame(_ buf: CVPixelBuffer, t: Int, w: Int, h: Int, fade: Bool = false) {
    CVPixelBufferLockBaseAddress(buf, [])
    defer { CVPixelBufferUnlockBaseAddress(buf, []) }
    let base = CVPixelBufferGetBaseAddress(buf)!.assumingMemoryBound(to: UInt8.self)
    let stride = CVPixelBufferGetBytesPerRow(buf)
    let scene = t / sceneLen
    let lt = t % sceneLen
    let sa = Int(hash(UInt32(scene), 1, 0) % 5) + 1
    let sb = Int(hash(UInt32(scene), 2, 0) % 5) + 1
    let hue = Int(hash(UInt32(scene), 3, 0) % 3)
    // 動く矩形
    struct R { var x: Int; var y: Int; var w: Int; var h: Int; var r: UInt8; var g: UInt8; var b: UInt8 }
    var rects: [R] = []
    for i in 0..<4 {
        let hh = hash(UInt32(scene), UInt32(10 + i), 0)
        let rw = Int(hh % UInt32(w / 4)) + w / 8
        let rh = Int((hh >> 8) % UInt32(h / 4)) + h / 8
        let vx = Int((hh >> 16) % 9) - 4
        let vy = Int((hh >> 20) % 7) - 3
        let x0 = Int(hh >> 4) % w
        let y0 = Int(hh >> 12) % h
        let x = ((x0 + vx * lt) % w + w) % w
        let y = ((y0 + vy * lt) % h + h) % h
        rects.append(R(x: x, y: y, w: rw, h: rh, r: UInt8(truncatingIfNeeded: hh), g: UInt8(truncatingIfNeeded: hh >> 8), b: UInt8(truncatingIfNeeded: hh >> 16)))
    }
    let textY0 = h * 3 / 4
    let textY1 = min(h, textY0 + 36)
    for y in 0..<h {
        let row = base + y * stride
        for x in 0..<w {
            // 背景: 斜めのグラデーション + ゆっくり動く
            let g = ((x * sa + y * sb) / 3 + lt * 2) & 255
            let tri = g < 128 ? g * 2 : (255 - g) * 2
            var r = tri, gg = (tri * 3 / 4 + 20), b = 255 - tri
            if hue == 1 { swap(&r, &b) } else if hue == 2 { swap(&gg, &b) }
            // 矩形
            for rc in rects {
                let dx = (x - rc.x + w) % w, dy = (y - rc.y + h) % h
                if dx < rc.w && dy < rc.h { r = Int(rc.r); gg = Int(rc.g); b = Int(rc.b) }
            }
            // 文字風（8x12 のセルを 1 画素/フレームで流す）
            if y >= textY0 && y < textY1 {
                let xx = x + lt + scene * 5
                let cx = xx / 8, cy = (y - textY0) / 12
                let hh = hash(UInt32(cx), UInt32(cy), UInt32(scene))
                let lx = xx % 8, ly = (y - textY0) % 12
                let bit = (hh >> UInt32((lx / 2 + (ly / 3) * 4) & 15)) & 1
                let on = bit == 1 && lx < 7 && ly < 10
                r = on ? 250 : 15; gg = on ? 250 : 15; b = on ? 250 : 15
            }
            // ノイズ（右下の区画）
            if x > w * 2 / 3 && y > h / 2 && y < textY0 {
                let n = Int(hash(UInt32(x), UInt32(y), UInt32(t)) & 15) - 8
                r += n; gg += n; b += n
            }
            // 細い縦横線（シャープなエッジ）
            if (x + lt * 3) % 64 == 0 || (y + t) % 97 == 0 { r = 255; gg = 255; b = 0 }
            if fade {
                // 明るさを周期的に変える（重み付き予測を誘う）
                let f = 40 + abs((t * 6) % 120 - 60)
                r = r * f / 100; gg = gg * f / 100; b = b * f / 100
            }
            let p = row + x * 4
            p[0] = UInt8(max(0, min(255, b)))
            p[1] = UInt8(max(0, min(255, gg)))
            p[2] = UInt8(max(0, min(255, r)))
            p[3] = 255
        }
    }
}

func encode(_ c: Config, to url: URL) throws {
    try? FileManager.default.removeItem(at: url)
    let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
    var props: [String: Any] = [
        AVVideoAverageBitRateKey: c.bitrate,
        AVVideoProfileLevelKey: c.profile,
        AVVideoMaxKeyFrameIntervalKey: c.gop,
        AVVideoAllowFrameReorderingKey: c.bframes,
        AVVideoExpectedSourceFrameRateKey: 30,
    ]
    if let cb = c.cabac {
        props[AVVideoH264EntropyModeKey] = cb ? AVVideoH264EntropyModeCABAC : AVVideoH264EntropyModeCAVLC
    }
    let settings: [String: Any] = [
        AVVideoCodecKey: AVVideoCodecType.h264,
        AVVideoWidthKey: c.w,
        AVVideoHeightKey: c.h,
        AVVideoCompressionPropertiesKey: props,
    ]
    let input = AVAssetWriterInput(mediaType: .video, outputSettings: settings)
    input.expectsMediaDataInRealTime = false
    let adaptor = AVAssetWriterInputPixelBufferAdaptor(
        assetWriterInput: input,
        sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: c.w,
            kCVPixelBufferHeightKey as String: c.h,
        ])
    writer.add(input)
    guard writer.startWriting() else { throw writer.error! }
    writer.startSession(atSourceTime: .zero)
    for t in 0..<c.frames {
        while !input.isReadyForMoreMediaData { Thread.sleep(forTimeInterval: 0.002) }
        var pb: CVPixelBuffer?
        CVPixelBufferPoolCreatePixelBuffer(nil, adaptor.pixelBufferPool!, &pb)
        fillFrame(pb!, t: t, w: c.w, h: c.h)
        if !adaptor.append(pb!, withPresentationTime: CMTime(value: CMTimeValue(t), timescale: 30)) {
            throw writer.error!
        }
    }
    input.markAsFinished()
    let sem = DispatchSemaphore(value: 0)
    writer.finishWriting { sem.signal() }
    sem.wait()
    if writer.status != .completed { throw writer.error! }
}

func encodeVT(_ c: Config, to url: URL) throws {
    try? FileManager.default.removeItem(at: url)
    var spec: [CFString: Any] = [:]
    if c.software {
        spec[kVTVideoEncoderSpecification_EncoderID] = "com.apple.videotoolbox.videoencoder.h264"
    } else {
        spec[kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder] = true
    }
    if c.lowLatency {
        spec[kVTVideoEncoderSpecification_EnableLowLatencyRateControl] = true
    }
    var session: VTCompressionSession?
    var st = VTCompressionSessionCreate(allocator: nil, width: Int32(c.w), height: Int32(c.h), codecType: kCMVideoCodecType_H264,
                                        encoderSpecification: spec as CFDictionary, imageBufferAttributes: nil, compressedDataAllocator: nil,
                                        outputCallback: nil, refcon: nil, compressionSessionOut: &session)
    guard st == noErr, let s = session else { throw NSError(domain: "vt create", code: Int(st)) }
    let profile: CFString
    switch c.profile {
    case AVVideoProfileLevelH264BaselineAutoLevel: profile = kVTProfileLevel_H264_Baseline_AutoLevel
    case AVVideoProfileLevelH264MainAutoLevel: profile = kVTProfileLevel_H264_Main_AutoLevel
    default: profile = kVTProfileLevel_H264_High_AutoLevel
    }
    var props: [CFString: Any] = [
        kVTCompressionPropertyKey_ProfileLevel: profile,
        kVTCompressionPropertyKey_AverageBitRate: c.bitrate,
        kVTCompressionPropertyKey_MaxKeyFrameInterval: c.gop,
        kVTCompressionPropertyKey_AllowFrameReordering: c.bframes,
        kVTCompressionPropertyKey_ExpectedFrameRate: 30,
        kVTCompressionPropertyKey_RealTime: false,
    ]
    if let cb = c.cabac {
        props[kVTCompressionPropertyKey_H264EntropyMode] = cb ? kVTH264EntropyMode_CABAC : kVTH264EntropyMode_CAVLC
    }
    for (k, v) in c.vt ?? [:] { props[k] = v }
    for (k, v) in props {
        let e = VTSessionSetProperty(s, key: k, value: v as CFTypeRef)
        if e != noErr { print("  \(c.name): \(k) = \(v) は使えない (\(e))") }
    }
    var samples: [CMSampleBuffer] = []
    let lock = NSLock()
    var pool: CVPixelBufferPool?
    CVPixelBufferPoolCreate(nil, nil, [
        kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
        kCVPixelBufferWidthKey as String: c.w,
        kCVPixelBufferHeightKey as String: c.h,
    ] as CFDictionary, &pool)
    for t in 0..<c.frames {
        var pb: CVPixelBuffer?
        CVPixelBufferPoolCreatePixelBuffer(nil, pool!, &pb)
        fillFrame(pb!, t: t, w: c.w, h: c.h, fade: c.fade)
        st = VTCompressionSessionEncodeFrame(s, imageBuffer: pb!, presentationTimeStamp: CMTime(value: CMTimeValue(t), timescale: 30),
                                             duration: CMTime(value: 1, timescale: 30), frameProperties: nil, infoFlagsOut: nil) { status, _, sb in
            if status == noErr, let sb = sb { lock.lock(); samples.append(sb); lock.unlock() }
        }
        if st != noErr { throw NSError(domain: "vt encode", code: Int(st)) }
    }
    VTCompressionSessionCompleteFrames(s, untilPresentationTimeStamp: .invalid)
    VTCompressionSessionInvalidate(s)
    guard let first = samples.first else { throw NSError(domain: "vt no output", code: 0) }
    let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
    let input = AVAssetWriterInput(mediaType: .video, outputSettings: nil, sourceFormatHint: CMSampleBufferGetFormatDescription(first))
    input.expectsMediaDataInRealTime = false
    writer.add(input)
    guard writer.startWriting() else { throw writer.error! }
    writer.startSession(atSourceTime: .zero)
    for sb in samples {
        while !input.isReadyForMoreMediaData { Thread.sleep(forTimeInterval: 0.002) }
        if !input.append(sb) { throw writer.error! }
    }
    input.markAsFinished()
    let sem = DispatchSemaphore(value: 0)
    writer.finishWriting { sem.signal() }
    sem.wait()
    if writer.status != .completed { throw writer.error! }
}

func reference(_ url: URL, to out: URL) throws -> Int {
    let asset = AVURLAsset(url: url)
    let sem = DispatchSemaphore(value: 0)
    var track: AVAssetTrack?
    Task {
        track = try? await asset.loadTracks(withMediaType: .video).first
        sem.signal()
    }
    sem.wait()
    guard let tr = track else { throw NSError(domain: "gen", code: 1) }
    let reader = try AVAssetReader(asset: asset)
    let o = AVAssetReaderTrackOutput(track: tr, outputSettings: [
        kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8Planar,
    ])
    o.alwaysCopiesSampleData = false
    reader.add(o)
    guard reader.startReading() else { throw reader.error! }
    var data = Data()
    var n = 0
    while let sb = o.copyNextSampleBuffer() {
        guard let pb = CMSampleBufferGetImageBuffer(sb) else { continue }
        CVPixelBufferLockBaseAddress(pb, .readOnly)
        for p in 0..<3 {
            let w = CVPixelBufferGetWidthOfPlane(pb, p)
            let h = CVPixelBufferGetHeightOfPlane(pb, p)
            let s = CVPixelBufferGetBytesPerRowOfPlane(pb, p)
            let base = CVPixelBufferGetBaseAddressOfPlane(pb, p)!
            for y in 0..<h {
                data.append(Data(bytes: base + y * s, count: w))
            }
        }
        CVPixelBufferUnlockBaseAddress(pb, .readOnly)
        n += 1
    }
    if reader.status == .failed { throw reader.error! }
    try data.write(to: out)
    return n
}

/// gen_synth の出力（.syn）を MP4 にする
func wrapSynth(_ src: URL, to url: URL) throws {
    let d = try Data(contentsOf: src)
    var p = 4
    func u32() -> Int { let v = d.subdata(in: p..<p + 4).withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) }; p += 4; return Int(v) }
    let al = u32()
    let avcc = d.subdata(in: p..<p + al)
    p += al
    // avcC から SPS・PPS を取り出す
    var q = 6
    let sl = Int(avcc[q]) << 8 | Int(avcc[q + 1]); q += 2
    let sps = avcc.subdata(in: q..<q + sl); q += sl + 1
    let pl = Int(avcc[q]) << 8 | Int(avcc[q + 1]); q += 2
    let pps = avcc.subdata(in: q..<q + pl)
    var fmt: CMFormatDescription?
    let st = sps.withUnsafeBytes { s in pps.withUnsafeBytes { pp in
        let ptrs = [s.bindMemory(to: UInt8.self).baseAddress!, pp.bindMemory(to: UInt8.self).baseAddress!]
        let sizes = [sps.count, pps.count]
        return CMVideoFormatDescriptionCreateFromH264ParameterSets(allocator: nil, parameterSetCount: 2, parameterSetPointers: ptrs,
                                                                   parameterSetSizes: sizes, nalUnitHeaderLength: 4, formatDescriptionOut: &fmt)
    } }
    if st != noErr { throw NSError(domain: "fmt", code: Int(st)) }
    let n = u32()
    var samples: [CMSampleBuffer] = []
    for k in 0..<n {
        let pts = Int32(bitPattern: UInt32(u32()))
        let len = u32()
        let bytes = d.subdata(in: p..<p + len)
        p += len
        var bb: CMBlockBuffer?
        CMBlockBufferCreateWithMemoryBlock(allocator: nil, memoryBlock: nil, blockLength: len, blockAllocator: nil, customBlockSource: nil,
                                           offsetToData: 0, dataLength: len, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &bb)
        _ = bytes.withUnsafeBytes { CMBlockBufferReplaceDataBytes(with: $0.baseAddress!, blockBuffer: bb!, offsetIntoDestination: 0, dataLength: len) }
        var timing = CMSampleTimingInfo(duration: CMTime(value: 1, timescale: 30), presentationTimeStamp: CMTime(value: CMTimeValue(pts), timescale: 30),
                                        decodeTimeStamp: CMTime(value: CMTimeValue(k), timescale: 30))
        var size = len
        var sb: CMSampleBuffer?
        CMSampleBufferCreateReady(allocator: nil, dataBuffer: bb, formatDescription: fmt, sampleCount: 1, sampleTimingEntryCount: 1,
                                  sampleTimingArray: &timing, sampleSizeEntryCount: 1, sampleSizeArray: &size, sampleBufferOut: &sb)
        // IDR（先頭の NAL が SPS）以外は同期サンプルでない
        if bytes[4] & 31 != 7, let a = CMSampleBufferGetSampleAttachmentsArray(sb!, createIfNecessary: true) {
            let dict = unsafeBitCast(CFArrayGetValueAtIndex(a, 0), to: CFMutableDictionary.self)
            CFDictionarySetValue(dict, Unmanaged.passUnretained(kCMSampleAttachmentKey_NotSync).toOpaque(), Unmanaged.passUnretained(kCFBooleanTrue).toOpaque())
        }
        samples.append(sb!)
    }
    try? FileManager.default.removeItem(at: url)
    let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
    let input = AVAssetWriterInput(mediaType: .video, outputSettings: nil, sourceFormatHint: fmt)
    input.expectsMediaDataInRealTime = false
    writer.add(input)
    guard writer.startWriting() else { throw writer.error! }
    writer.startSession(atSourceTime: samples.map { CMSampleBufferGetPresentationTimeStamp($0) }.min()!)
    for sb in samples {
        while !input.isReadyForMoreMediaData { Thread.sleep(forTimeInterval: 0.002) }
        if !input.append(sb) { throw writer.error! }
    }
    input.markAsFinished()
    let sem = DispatchSemaphore(value: 0)
    writer.finishWriting { sem.signal() }
    sem.wait()
    if writer.status != .completed { throw writer.error! }
}

let args = CommandLine.arguments
let outDir = URL(fileURLWithPath: args.count > 1 ? args[1] : "target/testdata")
let only = args.count > 2 ? args[2] : nil
try FileManager.default.createDirectory(at: outDir, withIntermediateDirectories: true)
if only == "synth" {
    // cargo run --example gen_synth が作った .syn を MP4 と基準 YUV にする
    for f in try FileManager.default.contentsOfDirectory(atPath: outDir.path).sorted() where f.hasSuffix(".syn") {
        let src = outDir.appendingPathComponent(f)
        let mp4 = src.deletingPathExtension().appendingPathExtension("mp4")
        let yuv = src.deletingPathExtension().appendingPathExtension("yuv")
        do {
            try wrapSynth(src, to: mp4)
            let n = try reference(mp4, to: yuv)
            print("\(f): \(n) frames")
        } catch {
            print("\(f): FAILED \(error)")
        }
    }
    exit(0)
}
for c in configs {
    if let o = only, !c.name.contains(o) { continue }
    let mp4 = outDir.appendingPathComponent(c.name + ".mp4")
    let yuv = outDir.appendingPathComponent(c.name + ".yuv")
    do {
        if c.vt != nil { try encodeVT(c, to: mp4) } else { try encode(c, to: mp4) }
        let n = try reference(mp4, to: yuv)
        print("\(c.name): \(n) frames")
    } catch {
        print("\(c.name): FAILED \(error)")
    }
}
