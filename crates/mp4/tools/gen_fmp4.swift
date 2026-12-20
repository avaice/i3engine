// Generates MP4 test media + reference.json via AVFoundation.
// usage: gen_fmp4 <outdir>
import Foundation
import AVFoundation
import CoreGraphics
import CoreVideo
import CryptoKit
import UniformTypeIdentifiers

let FPS: Int32 = 30
let DURATION_SEC = 6
let NFRAMES = Int(FPS) * DURATION_SEC
let ASR = 44100
let AFRAMES = ASR * DURATION_SEC
let CHUNK = 1024

func fail(_ m: String) -> Never { FileHandle.standardError.write((m + "\n").data(using: .utf8)!); exit(1) }

// MARK: - Source generation

func makeFrame(_ i: Int, _ w: Int, _ h: Int) -> CVPixelBuffer {
    var pb: CVPixelBuffer?
    CVPixelBufferCreate(nil, w, h, kCVPixelFormatType_32BGRA,
                        [kCVPixelBufferCGBitmapContextCompatibilityKey: true] as CFDictionary, &pb)
    let buf = pb!
    CVPixelBufferLockBaseAddress(buf, [])
    defer { CVPixelBufferUnlockBaseAddress(buf, []) }
    let cs = CGColorSpaceCreateDeviceRGB()
    let ctx = CGContext(data: CVPixelBufferGetBaseAddress(buf), width: w, height: h, bitsPerComponent: 8,
                        bytesPerRow: CVPixelBufferGetBytesPerRow(buf), space: cs,
                        bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    let t = CGFloat(i) / CGFloat(FPS)
    let W = CGFloat(w), H = CGFloat(h)
    // background gradient drifting over time
    let g = CGGradient(colorsSpace: cs, colors: [
        CGColor(red: 0.1 + 0.1 * sin(t), green: 0.2, blue: 0.5 + 0.2 * cos(t), alpha: 1),
        CGColor(red: 0.8, green: 0.5 + 0.3 * sin(t * 0.7), blue: 0.2, alpha: 1)] as CFArray, locations: [0, 1])!
    ctx.drawLinearGradient(g, start: .zero, end: CGPoint(x: W, y: H), options: [])
    // moving boxes
    let cols: [(CGFloat, CGFloat, CGFloat)] = [(1, 0.1, 0.1), (0.1, 1, 0.2), (1, 1, 0.1), (0.9, 0.2, 0.9)]
    for (k, c) in cols.enumerated() {
        let kk = CGFloat(k)
        let bw = W / 6, bh = H / 6
        let x = (W - bw) * (0.5 + 0.5 * sin(t * (1.1 + kk * 0.6) + kk))
        let y = (H - bh) * (0.5 + 0.5 * cos(t * (0.8 + kk * 0.5) + kk * 2))
        ctx.setFillColor(red: c.0, green: c.1, blue: c.2, alpha: 1)
        ctx.fill(CGRect(x: x, y: y, width: bw, height: bh))
    }
    // frame counter: 16 big binary squares along the bottom (robust to lossy coding)
    let sq = W / 16
    for b in 0..<16 {
        let on = (i >> (15 - b)) & 1 == 1
        ctx.setFillColor(gray: on ? 1 : 0, alpha: 1)
        ctx.fill(CGRect(x: CGFloat(b) * sq, y: 0, width: sq, height: sq))
    }
    // sweeping bar
    ctx.setFillColor(gray: 1, alpha: 1)
    ctx.fill(CGRect(x: W * CGFloat(i % NFRAMES) / CGFloat(NFRAMES), y: H - 6, width: 6, height: 6))
    return buf
}

func makeAudioChunk(start: Int, count: Int) -> CMSampleBuffer {
    var pcm = [Int16](repeating: 0, count: count * 2)
    for n in 0..<count {
        let s = start + n
        let t = Double(s) / Double(ASR)
        // left: sweep 300 -> 1500 Hz; right: 440 Hz with 0.1 s beep each second
        let phase = 2 * Double.pi * (300 * t + 0.5 * (1200.0 / Double(DURATION_SEC)) * t * t)
        let l = 0.4 * sin(phase)
        let beep = (t - floor(t)) < 0.1 ? 1.0 : 0.15
        let r = 0.4 * beep * sin(2 * Double.pi * 440 * t)
        pcm[n * 2] = Int16(l * 32767)
        pcm[n * 2 + 1] = Int16(r * 32767)
    }
    var asbd = AudioStreamBasicDescription(mSampleRate: Double(ASR), mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked, mBytesPerPacket: 4,
        mFramesPerPacket: 1, mBytesPerFrame: 4, mChannelsPerFrame: 2, mBitsPerChannel: 16, mReserved: 0)
    var fd: CMAudioFormatDescription?
    CMAudioFormatDescriptionCreate(allocator: nil, asbd: &asbd, layoutSize: 0, layout: nil, magicCookieSize: 0,
                                   magicCookie: nil, extensions: nil, formatDescriptionOut: &fd)
    let bytes = pcm.withUnsafeBytes { Data($0) }
    var bb: CMBlockBuffer?
    CMBlockBufferCreateWithMemoryBlock(allocator: nil, memoryBlock: nil, blockLength: bytes.count,
        blockAllocator: nil, customBlockSource: nil, offsetToData: 0, dataLength: bytes.count, flags: 0, blockBufferOut: &bb)
    bytes.withUnsafeBytes { _ = CMBlockBufferReplaceDataBytes(with: $0.baseAddress!, blockBuffer: bb!, offsetIntoDestination: 0, dataLength: bytes.count) }
    var sb: CMSampleBuffer?
    let st = CMAudioSampleBufferCreateReadyWithPacketDescriptions(allocator: nil, dataBuffer: bb!, formatDescription: fd!,
        sampleCount: count, presentationTimeStamp: CMTime(value: CMTimeValue(start), timescale: CMTimeScale(ASR)),
        packetDescriptions: nil, sampleBufferOut: &sb)
    if st != 0 { fail("audio sample buffer create failed \(st)") }
    return sb!
}

// MARK: - Writing

struct Spec {
    var video = true
    var audio = true
    var w = 320, h = 240
    var bitrate = 800_000
    var optimizeForNetwork = false
    var movieFragmentInterval: Double? = nil
    var hls = false  // fMP4 segments via delegate
}

final class SegCollector: NSObject, AVAssetWriterDelegate {
    var initSeg: Data?
    var segs: [Data] = []
    let lock = NSLock()
    func assetWriter(_ writer: AVAssetWriter, didOutputSegmentData segmentData: Data, segmentType: AVAssetSegmentType, segmentReport: AVAssetSegmentReport?) {
        lock.lock(); defer { lock.unlock() }
        if segmentType == .initialization { initSeg = segmentData } else { segs.append(segmentData) }
    }
}

func produce(_ spec: Spec, url: URL?, collector: SegCollector?) {
    let writer: AVAssetWriter
    if spec.hls {
        writer = AVAssetWriter(contentType: UTType.mpeg4Movie)
        writer.outputFileTypeProfile = .mpeg4AppleHLS
        writer.preferredOutputSegmentInterval = CMTime(seconds: 2, preferredTimescale: 1)
        writer.initialSegmentStartTime = .zero
        writer.delegate = collector
    } else {
        try? FileManager.default.removeItem(at: url!)
        do { writer = try AVAssetWriter(outputURL: url!, fileType: .mp4) } catch { fail("writer: \(error)") }
        writer.shouldOptimizeForNetworkUse = spec.optimizeForNetwork
        if let f = spec.movieFragmentInterval {
            writer.movieFragmentInterval = CMTime(seconds: f, preferredTimescale: 600)
            writer.initialMovieFragmentInterval = CMTime(seconds: f, preferredTimescale: 600)
        }
    }
    var vin: AVAssetWriterInput?, ain: AVAssetWriterInput?
    if spec.video {
        let v = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: spec.w, AVVideoHeightKey: spec.h,
            AVVideoCompressionPropertiesKey: [
                AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel,
                AVVideoAllowFrameReorderingKey: true,
                AVVideoMaxKeyFrameIntervalKey: 30,
                AVVideoAverageBitRateKey: spec.bitrate,
                AVVideoExpectedSourceFrameRateKey: 30]])
        v.expectsMediaDataInRealTime = false
        writer.add(v); vin = v
    }
    if spec.audio {
        let a = AVAssetWriterInput(mediaType: .audio, outputSettings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC, AVNumberOfChannelsKey: 2, AVSampleRateKey: ASR, AVEncoderBitRateKey: 128_000])
        a.expectsMediaDataInRealTime = false
        writer.add(a); ain = a
    }
    guard writer.startWriting() else { fail("startWriting: \(String(describing: writer.error))") }
    writer.startSession(atSourceTime: .zero)

    var vi = 0, ai = 0
    while (vin != nil && vi < NFRAMES) || (ain != nil && ai < AFRAMES) {
        var progressed = false
        let vt = vin != nil && vi < NFRAMES ? Double(vi) / Double(FPS) : Double.infinity
        let at = ain != nil && ai < AFRAMES ? Double(ai) / Double(ASR) : Double.infinity
        let vReady = vin?.isReadyForMoreMediaData ?? false, aReady = ain?.isReadyForMoreMediaData ?? false
        if vt.isFinite, vReady, vt <= at || !aReady || at.isInfinite, let v = vin {
            let pb = makeFrame(vi, spec.w, spec.h)
            var fd: CMVideoFormatDescription?
            CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: pb, formatDescriptionOut: &fd)
            var timing = CMSampleTimingInfo(duration: CMTime(value: 1, timescale: FPS),
                presentationTimeStamp: CMTime(value: CMTimeValue(vi), timescale: FPS), decodeTimeStamp: .invalid)
            var sb: CMSampleBuffer?
            CMSampleBufferCreateReadyWithImageBuffer(allocator: nil, imageBuffer: pb, formatDescription: fd!, sampleTiming: &timing, sampleBufferOut: &sb)
            if !v.append(sb!) { fail("video append: \(String(describing: writer.error))") }
            vi += 1; progressed = true
            if vi == NFRAMES { v.markAsFinished() }
        } else if at.isFinite, aReady, let a = ain {
            let n = min(CHUNK, AFRAMES - ai)
            if !a.append(makeAudioChunk(start: ai, count: n)) { fail("audio append: \(String(describing: writer.error))") }
            ai += n; progressed = true
            if ai >= AFRAMES { a.markAsFinished() }
        }
        if !progressed {
            if writer.status == .failed { fail("writer failed: \(String(describing: writer.error))") }
            usleep(500)
        }
    }
    let sem = DispatchSemaphore(value: 0)
    writer.finishWriting { sem.signal() }
    sem.wait()
    if writer.status != .completed { fail("finish failed: \(String(describing: writer.error))") }
}

func writeSegments(_ spec: Spec, prefix: String, dir: URL) -> [URL] {
    var spec = spec; spec.hls = true
    let c = SegCollector()
    produce(spec, url: nil, collector: c)
    guard let ini = c.initSeg else { fail("no init segment for \(prefix)") }
    let iu = dir.appendingPathComponent("\(prefix)_init.mp4")
    try! ini.write(to: iu)
    var all = ini
    for (k, s) in c.segs.enumerated() {
        try! s.write(to: dir.appendingPathComponent(String(format: "\(prefix)_seg_%03d.m4s", k + 1)))
        all.append(s)
    }
    let au = dir.appendingPathComponent("\(prefix)_all.mp4")
    try! all.write(to: au)
    print("\(prefix): init + \(c.segs.count) segments")
    return [au]
}

// MARK: - Reference

func hex(_ d: Data) -> String { SHA256.hash(data: d).map { String(format: "%02x", $0) }.joined() }
func rational(_ t: CMTime) -> [String: Any] {
    t.isValid && t.isNumeric ? ["value": Int64(t.value), "timescale": Int(t.timescale), "seconds": t.seconds] : ["invalid": true]
}

func describe(_ url: URL) -> [String: Any] {
    let asset = AVURLAsset(url: url)
    let sem = DispatchSemaphore(value: 0)
    var tracks: [AVAssetTrack] = []
    var dur = CMTime.invalid
    Task { tracks = (try? await asset.load(.tracks)) ?? []; dur = (try? await asset.load(.duration)) ?? .invalid; sem.signal() }
    sem.wait()
    var out: [String: Any] = ["duration": rational(dur), "tracks": [Any]()]
    var tarr: [[String: Any]] = []
    for tr in tracks {
        var info: [String: Any] = [:]
        let s2 = DispatchSemaphore(value: 0)
        var ts: CMTimeScale = 0, range = CMTimeRange.invalid, fr: Float = 0, size = CGSize.zero, rate: Float = 0
        var fmts: [CMFormatDescription] = []
        Task {
            ts = (try? await tr.load(.naturalTimeScale)) ?? 0
            range = (try? await tr.load(.timeRange)) ?? .invalid
            fr = (try? await tr.load(.nominalFrameRate)) ?? 0
            size = (try? await tr.load(.naturalSize)) ?? .zero
            rate = (try? await tr.load(.estimatedDataRate)) ?? 0
            fmts = (try? await tr.load(.formatDescriptions)) ?? []
            s2.signal()
        }
        s2.wait()
        info["trackID"] = Int(tr.trackID)
        info["mediaType"] = tr.mediaType.rawValue
        info["timescale"] = Int(ts)
        info["duration"] = rational(range.duration)
        info["startTime"] = rational(range.start)
        info["nominalFrameRate"] = Double(fr)
        info["estimatedDataRate"] = Double(rate)
        if tr.mediaType == .video { info["width"] = Int(size.width); info["height"] = Int(size.height) }
        if let f = fmts.first {
            let sub = CMFormatDescriptionGetMediaSubType(f)
            info["codec"] = String(format: "%c%c%c%c", (sub >> 24) & 255, (sub >> 16) & 255, (sub >> 8) & 255, sub & 255)
            if tr.mediaType == .audio, let a = CMAudioFormatDescriptionGetStreamBasicDescription(f)?.pointee {
                info["sampleRate"] = a.mSampleRate; info["channels"] = Int(a.mChannelsPerFrame)
            }
        }
        var samples: [[String: Any]] = []
        do {
            let reader = try AVAssetReader(asset: asset)
            let o = AVAssetReaderTrackOutput(track: tr, outputSettings: nil)
            o.alwaysCopiesSampleData = true
            reader.add(o)
            guard reader.startReading() else { fail("reader \(url.lastPathComponent): \(String(describing: reader.error))") }
            while let sb = o.copyNextSampleBuffer() {
                let n = CMSampleBufferGetNumSamples(sb)
                guard n > 0, let bb = CMSampleBufferGetDataBuffer(sb) else { continue }
                var sizes = [Int](repeating: 0, count: n)
                CMSampleBufferGetSampleSizeArray(sb, entryCount: n, arrayToFill: &sizes, entriesNeededOut: nil)
                let total = CMBlockBufferGetDataLength(bb)
                var data = Data(count: total)
                data.withUnsafeMutableBytes { _ = CMBlockBufferCopyDataBytes(bb, atOffset: 0, dataLength: total, destination: $0.baseAddress!) }
                let att = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: false) as? [[CFString: Any]]
                var off = 0
                for k in 0..<n {
                    var ti = CMSampleTimingInfo()
                    CMSampleBufferGetSampleTimingInfo(sb, at: k, timingInfoOut: &ti)
                    let sz = sizes[k]
                    var e: [String: Any] = [
                        "dts": rational(ti.decodeTimeStamp.isValid ? ti.decodeTimeStamp : ti.presentationTimeStamp),
                        "pts": rational(ti.presentationTimeStamp), "duration": rational(ti.duration),
                        "size": sz,
                        "isSync": !((att?[min(k, (att?.count ?? 1) - 1)][kCMSampleAttachmentKey_NotSync] as? Bool) ?? false),
                        "sha256": hex(data.subdata(in: off..<off + sz))]
                    if k == 0, let tr = CMGetAttachment(sb, key: kCMSampleBufferAttachmentKey_TrimDurationAtStart, attachmentModeOut: nil) {
                        e["trimStart"] = rational(CMTimeMakeFromDictionary(tr as! CFDictionary))
                    }
                    samples.append(e); off += sz
                }
            }
            if reader.status == .failed { fail("reader failed \(url.lastPathComponent): \(String(describing: reader.error))") }
        } catch { fail("AVAssetReader \(url.lastPathComponent): \(error)") }
        info["sampleCount"] = samples.count
        info["samples"] = samples
        tarr.append(info)
    }
    out["tracks"] = tarr
    out["fileSize"] = (try? FileManager.default.attributesOfItem(atPath: url.path)[.size] as? Int) ?? 0
    return out
}

// MARK: - Main

guard CommandLine.arguments.count >= 2 else { fail("usage: gen_fmp4 <outdir>") }
let dir = URL(fileURLWithPath: CommandLine.arguments[1])
try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
func u(_ n: String) -> URL { dir.appendingPathComponent(n) }

var base = Spec()
produce(base, url: u("plain.mp4"), collector: nil)
base.optimizeForNetwork = true
produce(base, url: u("plain_moovfirst.mp4"), collector: nil)
var big = Spec(); big.w = 640; big.h = 360; big.bitrate = 1_500_000
produce(big, url: u("plain_640x360.mp4"), collector: nil)

var refFiles = ["plain.mp4", "plain_moovfirst.mp4", "plain_640x360.mp4"]
refFiles += writeSegments(Spec(), prefix: "frag", dir: dir).map { $0.lastPathComponent }
var vo = Spec(); vo.audio = false
refFiles += writeSegments(vo, prefix: "frag_video", dir: dir).map { $0.lastPathComponent }
var ao = Spec(); ao.video = false
refFiles += writeSegments(ao, prefix: "frag_audio", dir: dir).map { $0.lastPathComponent }

var ref: [String: Any] = [
    "_notes": "sha256 = SHA-256 hex of sample bytes; samples from AVAssetReader passthrough; times as value/timescale + seconds",
    "files": [String: Any]()]
var files: [String: Any] = [:]
for f in refFiles { files[f] = describe(u(f)); print("reference: \(f)") }
ref["files"] = files
let json = try! JSONSerialization.data(withJSONObject: ref, options: [.prettyPrinted, .sortedKeys])
try! json.write(to: u("reference.json"))
