#if canImport(UIKit)
import ArdiaDesign
import SwiftUI
import UIKit

public struct PasswordSaveBanner: View {
  let offer: SaveOffer
  let answer: (Bool?) -> Void

  public init(offer: SaveOffer, answer: @escaping (Bool?) -> Void) {
    self.offer = offer
    self.answer = answer
  }

  @State private var offset = SpringAnimator(0, scale: 100)
  @State private var dragBase: Double?
  @State private var height: CGFloat = 160
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @ScaledMetric(relativeTo: .headline) private var keySide: CGFloat = 36

  public var body: some View {
    VStack(alignment: .leading, spacing: OverlayMetrics.padding) {
      HStack(alignment: dynamicTypeSize.isAccessibilitySize ? .top : .center, spacing: Spacing.small) {
        if !dynamicTypeSize.isAccessibilitySize {
          Image(systemName: "key.fill")
            .textRole(.supporting).fontWeight(.semibold)
            .foregroundStyle(.tint)
            .frame(width: keySide, height: keySide)
            .background(.tint.opacity(0.14), in: .circle)
            .accessibilityHidden(true)
        }
        VStack(alignment: .leading, spacing: Spacing.scale[2]) {
          Text(offer.title)
            .textRole(.label)
            .accessibilityAddTraits(.isHeader)
          Text(offer.detail)
            .textRole(.supporting)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
            .lineLimit(dynamicTypeSize.isAccessibilitySize ? 3 : 1)
            .truncationMode(.middle)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        Button { answer(nil) } label: {
          Label(String(localized: "Not Now"), systemImage: "xmark")
            .labelStyle(.iconOnly)
            .textRole(.supporting).fontWeight(.semibold)
            .foregroundStyle(SemanticColor.supporting.scheme.style)
            .frame(minWidth: HitTarget.minimum, minHeight: HitTarget.minimum)
            .contentShape(.rect)
        }
        .buttonStyle(.ardiaGlyphOnGlass)
        .padding(.trailing, -Spacing.tight)
      }
      choices
    }
    .padding(OverlayMetrics.padding)
    .clarityGlass(.regular, in: .rect(cornerRadius: OverlayMetrics.bannerCorner, style: .continuous))
    .containerShape(.rect(cornerRadius: OverlayMetrics.bannerCorner, style: .continuous))
    .frame(maxWidth: OverlayMetrics.bannerWidth)
    .padding(.horizontal, Spacing.small)
    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
    .offset(y: offset.value)
    .gesture(swipeAway)
    .accessibilityElement(children: .contain)
    .accessibilityAction(.escape) { answer(nil) }
  }

  private var choices: some View {
    ViewThatFits(in: .horizontal) {
      HStack(spacing: Spacing.tight) { choiceButtons(lines: 1) }
      VStack(spacing: Spacing.tight) { choiceButtons(lines: nil) }
    }
    .textRole(.supporting).fontWeight(.semibold)
    .controlSize(.large)
    .buttonBorderShape(.capsule)
  }

  @ViewBuilder
  private func choiceButtons(lines: Int?) -> some View {
    Button { answer(false) } label: {
      Text(offer.decline)
        .lineLimit(lines)
        .fixedSize(horizontal: lines != nil, vertical: false)
        .frame(maxWidth: lines == nil ? .infinity : nil)
    }
    .buttonStyle(.glass)
    Button { answer(true) } label: {
      Text(offer.confirm).lineLimit(lines).fixedSize(horizontal: lines != nil, vertical: false).frame(maxWidth: .infinity)
    }
    .buttonStyle(.glassProminent)
  }

  private var swipeAway: some Gesture {
    DragGesture(minimumDistance: 6)
      .onChanged { value in
        let base = dragBase ?? offset.stop()
        if dragBase == nil { dragBase = base }
        let raised = -(base + value.translation.height)
        offset.set(-Fling.follow(raised, dimension: OverlayMetrics.resistance))
      }
      .onEnded { value in
        dragBase = nil
        let raised = -offset.value
        let speed = -value.velocity.height
        guard Fling.commits(translation: raised, velocity: speed, distance: OverlayMetrics.dismissDistance) else {
          offset.animate(to: 0, velocity: -speed, token: Motion.handoff)
          return
        }
        let exit = -(height + OverlayMetrics.exitClearance)
        if reduceMotion {
          answer(nil)
        } else {
          offset.animate(to: exit, velocity: -max(speed, 0), token: Motion.handoff) { answer(nil) }
        }
      }
  }
}

public struct LoginOfferPill: ViewModifier {
  let tab: WebTab
  let bottomPadding: CGFloat

  public init(tab: WebTab, bottomPadding: CGFloat) {
    self.tab = tab
    self.bottomPadding = bottomPadding
  }

  @State private var container = CGRect.zero
  @State private var keyboardTop: CGFloat?
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  public func body(content: Content) -> some View {
    let padding = LoginOfferPlacement.bottomPadding(resting: bottomPadding, container: container, keyboardTop: keyboardTop)
    content
      .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { container = $0 }
      .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillChangeFrameNotification)) { note in
        keyboardTop = (note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect)?.minY
      }
      .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in keyboardTop = nil }
      .overlay(alignment: .bottom) {
        if let offer = tab.state.loginOffer, !LoginOfferPlacement.isCovered(tabID: tab.id, peekSourceID: tab.session?.peek?.sourceID) {
          PasswordFillPill(offer: offer, fill: { tab.fill($0) }, dismiss: { tab.dismissLoginOffer() })
            .padding(.bottom, padding)
            .animation(Motion.layout.animation(reduceMotion: reduceMotion), value: padding)
            .transition(.opacity)
        }
      }
  }
}

struct PasswordFillPill: View {
  let offer: LoginOffer
  let fill: (SavedLogin) -> Void
  let dismiss: () -> Void

  @State private var offset = SpringAnimator(0, scale: 100)
  @State private var dragBase: Double?
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    Group {
      if offer.logins.count == 1, let only = offer.logins.first {
        Button { fill(only) } label: { label }
      } else {
        Menu {
          Section(offer.origin.host) {
            ForEach(offer.logins.prefix(LoginOffer.menuRows)) { login in
              Button { fill(login) } label: {
                Text(login.username.isEmpty ? String(localized: "No Username") : login.username)
                if !login.profile.isEmpty { Text(login.profile) }
              }
            }
          }
        } label: { label }
      }
    }
    .buttonStyle(.glass)
    .buttonBorderShape(.capsule)
    .controlSize(.large)
    .offset(y: offset.value)
    .opacity(1 - min(max(offset.value / OverlayMetrics.pillExit, 0), 1))
    .simultaneousGesture(swipeDown)
    .accessibilityAction(named: String(localized: "Not Now"), dismiss)
  }

  private var label: some View {
    Label(offer.title, systemImage: "key.fill")
      .textRole(.body).fontWeight(.medium)
      .lineLimit(1)
      .frame(minWidth: OverlayMetrics.pillMinimumWidth)
  }

  private var swipeDown: some Gesture {
    DragGesture(minimumDistance: 6)
      .onChanged { value in
        let base = dragBase ?? offset.stop()
        if dragBase == nil { dragBase = base }
        offset.set(Fling.follow(base + value.translation.height, dimension: OverlayMetrics.resistance))
      }
      .onEnded { value in
        dragBase = nil
        let lowered = offset.value
        let speed = value.velocity.height
        guard Fling.commits(translation: lowered, velocity: speed, distance: OverlayMetrics.pillDismissDistance) else {
          offset.animate(to: 0, velocity: speed, token: Motion.handoff)
          return
        }
        if reduceMotion {
          dismiss()
        } else {
          offset.animate(to: OverlayMetrics.pillExit, velocity: max(speed, 0), token: Motion.handoff) { dismiss() }
        }
      }
  }
}
#endif
