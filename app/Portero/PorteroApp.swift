import SwiftUI

@main
struct PorteroApp: App {
    @State private var model = MenuModel()

    var body: some Scene {
        MenuBarExtra {
            MenuPopover(state: model.state)
                .background(PopoverVisibility { model.setPopoverOpen($0) })
        } label: {
            HStack(spacing: 4) {
                Image("PorteroMenuIcon")
                    .renderingMode(.template)
                    .resizable()
                    .scaledToFit()
                    .frame(width: 18, height: 18)
                if let snapshot = model.state.snapshot {
                    Text(verbatim: snapshot.developmentCount.formatted())
                        .monospacedDigit()
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text("menu.title"))
            .accessibilityValue(Text(verbatim: model.state.snapshot?.developmentCount.formatted() ?? ""))
        }
        .menuBarExtraStyle(.window)
    }
}
