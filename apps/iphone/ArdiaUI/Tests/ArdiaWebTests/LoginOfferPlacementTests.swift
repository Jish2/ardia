import CoreGraphics
import Testing
@testable import ArdiaWeb

struct LoginOfferPlacementTests {
  private let page = CGRect(x: 0, y: 0, width: 402, height: 874)

  @Test func restsAboveTheBarWithoutAKeyboard() {
    #expect(LoginOfferPlacement.bottomPadding(resting: 92, container: page, keyboardTop: nil) == 92)
    #expect(LoginOfferPlacement.bottomPadding(resting: 92, container: page, keyboardTop: 874) == 92)
  }

  @Test func staysAboveTheKeyboardAndItsAccessoryBar() {
    let padding = LoginOfferPlacement.bottomPadding(resting: 92, container: page, keyboardTop: 488)
    #expect(page.maxY - padding < 488)
  }

  @Test func measuresFromTheContainerThatShowsIt() {
    let card = CGRect(x: 12, y: 80, width: 378, height: 700)
    #expect(card.maxY - LoginOfferPlacement.bottomPadding(resting: 12, container: card, keyboardTop: 488) < 488)
    #expect(LoginOfferPlacement.bottomPadding(resting: 12, container: card, keyboardTop: 800) == 12)
  }

  @Test func aPageUnderPeekLeavesTheButtonToPeek() {
    #expect(LoginOfferPlacement.isCovered(tabID: "page", peekSourceID: "page"))
    #expect(!LoginOfferPlacement.isCovered(tabID: "peek-1", peekSourceID: "page"))
    #expect(!LoginOfferPlacement.isCovered(tabID: "page", peekSourceID: nil))
  }

  @Test func neverDropsBelowItsRestingPlace() {
    #expect(LoginOfferPlacement.bottomPadding(resting: 92, container: page, keyboardTop: 850) == 92)
  }
}
