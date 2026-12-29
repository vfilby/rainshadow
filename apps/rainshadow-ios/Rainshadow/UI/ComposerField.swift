import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// The composer's text box: a `UITextView`, because a SwiftUI `TextField` drops pasted images.
/// With `onImage` set, Paste (edit menu, ⌘V, keyboard stickers) of an image hands it over
/// instead of doing nothing. Grows from one line to `maxLines`, then scrolls.
struct ComposerField: UIViewRepresentable {
    @Binding var text: String
    var placeholder: String
    var maxLines = 6
    var onImage: ((UIImage) -> Void)?

    func makeUIView(context: Context) -> PastingTextView {
        let v = PastingTextView()
        v.delegate = context.coordinator
        v.font = .preferredFont(forTextStyle: .body)
        v.adjustsFontForContentSizeCategory = true
        v.textColor = UIColor(Theme.fg)
        v.tintColor = UIColor(Theme.accent)
        v.backgroundColor = .clear
        v.textContainerInset = UIEdgeInsets(top: 8, left: 12, bottom: 8, right: 12)
        v.textContainer.lineFragmentPadding = 0
        v.isScrollEnabled = false
        v.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        v.accessibilityIdentifier = "composer"
        v.pasteConfiguration = UIPasteConfiguration(acceptableTypeIdentifiers:
            [UTType.image.identifier, UTType.plainText.identifier, UTType.url.identifier])
        return v
    }

    func updateUIView(_ v: PastingTextView, context: Context) {
        context.coordinator.parent = self
        if v.text != text { v.text = text }
        v.onImage = onImage
        v.accessibilityLabel = placeholder
        v.placeholder.text = placeholder
        v.placeholder.isHidden = !text.isEmpty
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView v: PastingTextView, context: Context) -> CGSize? {
        let width = proposal.width ?? 200
        let fit = v.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height
        let line = v.font?.lineHeight ?? 20
        let cap = ceil(line * CGFloat(maxLines)) + v.textContainerInset.top + v.textContainerInset.bottom
        let scrolls = fit > cap
        if v.isScrollEnabled != scrolls {
            DispatchQueue.main.async { v.isScrollEnabled = scrolls }
        }
        return CGSize(width: width, height: min(fit, cap))
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: ComposerField
        init(_ parent: ComposerField) { self.parent = parent }

        func textViewDidChange(_ v: UITextView) {
            parent.text = v.text
        }
    }
}

final class PastingTextView: UITextView {
    var onImage: ((UIImage) -> Void)?
    let placeholder = UILabel()

    override init(frame: CGRect, textContainer: NSTextContainer?) {
        super.init(frame: frame, textContainer: textContainer)
        placeholder.font = .preferredFont(forTextStyle: .body)
        placeholder.adjustsFontForContentSizeCategory = true
        placeholder.textColor = UIColor(Theme.faint)
        placeholder.isAccessibilityElement = false
        placeholder.translatesAutoresizingMaskIntoConstraints = false
        addSubview(placeholder)
        NSLayoutConstraint.activate([
            placeholder.leadingAnchor.constraint(equalTo: frameLayoutGuide.leadingAnchor, constant: 12),
            placeholder.trailingAnchor.constraint(lessThanOrEqualTo: frameLayoutGuide.trailingAnchor, constant: -12),
            placeholder.topAnchor.constraint(equalTo: frameLayoutGuide.topAnchor, constant: 8),
        ])
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    /// An image on the pasteboard, unless it also carries real text (rich text copied from a
    /// page): that pastes as text, as before. A bare link next to the image (Safari's Copy on
    /// an image) doesn't count as text.
    private var pastesImage: Bool {
        let pb = UIPasteboard.general
        guard onImage != nil, pb.hasImages else { return false }
        guard pb.hasStrings, let s = pb.string?.trimmingCharacters(in: .whitespacesAndNewlines), !s.isEmpty else { return true }
        return URL(string: s)?.scheme != nil && !s.contains(" ")
    }

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        if action == #selector(paste(_:)) && onImage != nil && UIPasteboard.general.hasImages { return true }
        return super.canPerformAction(action, withSender: sender)
    }

    override func paste(_ sender: Any?) {
        if pastesImage, let img = UIPasteboard.general.image {
            onImage?(img)
        } else {
            super.paste(sender)
        }
    }

    /// Keyboard stickers and drops arrive as item providers.
    override func paste(itemProviders: [NSItemProvider]) {
        guard let onImage, let p = itemProviders.first(where: { $0.canLoadObject(ofClass: UIImage.self) }),
              !itemProviders.contains(where: { $0.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) })
        else {
            super.paste(itemProviders: itemProviders)
            return
        }
        p.loadObject(ofClass: UIImage.self) { obj, _ in
            guard let img = obj as? UIImage else { return }
            DispatchQueue.main.async { onImage(img) }
        }
    }
}
