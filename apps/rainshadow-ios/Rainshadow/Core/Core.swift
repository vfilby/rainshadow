// The bridge to rainshadow-core (crates/rainshadow-ffi). Keys, MLS state and passcodes stay
// in Rust; Swift sends JSON arguments and gets display DTOs (JSON) or file bytes back.

import Foundation
import RainshadowFFI

/// An error from the core: a stable `kind` (`wrong_passcode`, `offline`, `not_permitted`, …)
/// and a message already phrased for display.
struct CoreError: Error, Decodable, LocalizedError, Equatable {
    let kind: String
    let message: String
    var errorDescription: String? { message }
}

/// JSON arguments. Literals build it: `["network": .s(id), "closed": .b(false)]`.
enum J: Encodable {
    case s(String)
    case b(Bool)
    case i(Int)
    case null
    case o([String: J])
    case a([J])

    func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .s(let v): try c.encode(v)
        case .b(let v): try c.encode(v)
        case .i(let v): try c.encode(v)
        case .null: try c.encodeNil()
        case .o(let v): try c.encode(v)
        case .a(let v): try c.encode(v)
        }
    }

    static func opt(_ s: String?) -> J { s.map(J.s) ?? .null }
}

private final class Pending {
    let cont: CheckedContinuation<Data, Error>
    init(_ c: CheckedContinuation<Data, Error>) { cont = c }
}

/// One per process: the Rust handle lives until the app exits.
final class Core: @unchecked Sendable {
    static let shared = Core()

    private var handle: OpaquePointer?
    /// Raw `EventDto` JSON, delivered on a Rust thread.
    private var eventSink: (@Sendable (Data) -> Void)?

    static let decoder: JSONDecoder = {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }()

    func start(dataDir: URL, pollMs: UInt64, onEvent: @escaping @Sendable (Data) -> Void) {
        precondition(handle == nil, "Core.start called twice")
        eventSink = onEvent
        let ctx = Unmanaged.passUnretained(self).toOpaque()
        handle = dataDir.path.withCString { path in
            rs_init(path, pollMs, { ctx, _, data, len in
                guard let ctx, let data else { return }
                let core = Unmanaged<Core>.fromOpaque(ctx).takeUnretainedValue()
                core.eventSink?(Data(bytes: data, count: len))
            }, ctx)
        }
        precondition(handle != nil, "rs_init failed")
    }

    /// Raw call: JSON (or bytes) on success, `CoreError` on failure.
    func raw(_ method: String, _ args: [String: J] = [:], body: Data? = nil) async throws -> Data {
        guard let handle else { throw CoreError(kind: "startup", message: "rainshadow isn't running") }
        let argData = try JSONEncoder().encode(args)
        return try await withCheckedThrowingContinuation { cont in
            let ctx = Unmanaged.passRetained(Pending(cont)).toOpaque()
            let done: RsCallback = { ctx, ok, data, len in
                let p = Unmanaged<Pending>.fromOpaque(ctx!).takeRetainedValue()
                let bytes = data.map { Data(bytes: $0, count: len) } ?? Data()
                if ok {
                    p.cont.resume(returning: bytes)
                } else {
                    let e = (try? JSONDecoder().decode(CoreError.self, from: bytes))
                        ?? CoreError(kind: "internal", message: "rainshadow failed")
                    p.cont.resume(throwing: e)
                }
            }
            method.withCString { m in
                argData.withUnsafeBytes { a in
                    let ap = a.bindMemory(to: UInt8.self).baseAddress
                    if let body, !body.isEmpty {
                        body.withUnsafeBytes { b in
                            rs_call(handle, m, ap, a.count, b.bindMemory(to: UInt8.self).baseAddress, b.count, done, ctx)
                        }
                    } else {
                        rs_call(handle, m, ap, a.count, nil, 0, done, ctx)
                    }
                }
            }
        }
    }

    func call<T: Decodable>(_ method: String, _ args: [String: J] = [:], body: Data? = nil, as: T.Type = T.self) async throws -> T {
        let data = try await raw(method, args, body: body)
        return try Core.decoder.decode(T.self, from: data)
    }

    /// For calls whose result doesn't matter (`null`).
    func run(_ method: String, _ args: [String: J] = [:]) async throws {
        _ = try await raw(method, args)
    }

    /// A call that carries a secret (passcodes as UTF-8): it goes as the body, never inside
    /// the JSON arguments (a String, which can't be wiped), and `secret` is zeroed here once
    /// the call is over. Rust wipes its own copy. The text field's String is the one copy
    /// left that can't be wiped.
    func callSecret<T: Decodable>(_ method: String, secret: inout [UInt8], as: T.Type = T.self) async throws -> T {
        defer { Core.wipe(&secret) }
        let data = try await rawSecret(method, secret)
        return try Core.decoder.decode(T.self, from: data)
    }

    /// The body is passed from the array's own storage (no `Data` copy is made).
    private func rawSecret(_ method: String, _ secret: [UInt8]) async throws -> Data {
        guard let handle else { throw CoreError(kind: "startup", message: "rainshadow isn't running") }
        return try await withCheckedThrowingContinuation { cont in
            let ctx = Unmanaged.passRetained(Pending(cont)).toOpaque()
            let done: RsCallback = { ctx, ok, data, len in
                let p = Unmanaged<Pending>.fromOpaque(ctx!).takeRetainedValue()
                let bytes = data.map { Data(bytes: $0, count: len) } ?? Data()
                if ok {
                    p.cont.resume(returning: bytes)
                } else {
                    let e = (try? JSONDecoder().decode(CoreError.self, from: bytes))
                        ?? CoreError(kind: "internal", message: "rainshadow failed")
                    p.cont.resume(throwing: e)
                }
            }
            // Rust copies the body before rs_call returns.
            method.withCString { m in
                secret.withUnsafeBufferPointer { b in
                    rs_call(handle, m, nil, 0, b.baseAddress, b.count, done, ctx)
                }
            }
        }
    }

    /// A passcode as the body of `callSecret`.
    static func passcodeBytes(_ passcode: String) -> [UInt8] { Array(passcode.utf8) }

    /// Zero a buffer in place (`memset_s` isn't optimised away).
    static func wipe(_ b: inout [UInt8]) {
        b.withUnsafeMutableBytes { p in
            if let base = p.baseAddress { _ = memset_s(base, p.count, 0, p.count) }
        }
    }
}
