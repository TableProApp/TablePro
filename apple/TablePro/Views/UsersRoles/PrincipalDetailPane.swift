import SwiftUI
import TableProPluginKit

struct PrincipalDetailPane: View {
    @ObservedObject var viewModel: UsersRolesViewModel

    var body: some View {
        VStack(spacing: 0) {
            if let principal = viewModel.selectedPrincipal {
                header(principal)
                Divider()
                content(principal)
            } else {
                UnavailableStateView(
                    String(localized: "No Selection"),
                    systemImage: "person.2",
                    description: Text("Select a user or role to view its privileges.")
                )
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func header(_ principal: PluginPrincipalInfo) -> some View {
        HStack(spacing: 8) {
            Label(
                principal.ref.displayName,
                systemImage: principal.isRole ? "person.2" : "person"
            )
            .font(.subheadline.weight(.medium))
            .lineLimit(1)

            if viewModel.changeManager.stage(of: principal.ref) != .unchanged {
                Text(String(localized: "Modified"))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            Spacer()

            Picker(String(localized: "View"), selection: $viewModel.detailSegment) {
                ForEach(UsersRolesViewModel.DetailSegment.allCases) { segment in
                    Text(segment.title).tag(segment)
                }
            }
            .labelsHidden()
            .viewSwitcherStyle()
            .fixedSize()
            .accessibilityIdentifier("usersroles-detail-segment")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .paneBarBackground(Color(nsColor: .controlBackgroundColor))
    }

    @ViewBuilder
    private func content(_ principal: PluginPrincipalInfo) -> some View {
        switch viewModel.detailSegment {
        case .privileges:
            PrivilegeEditorPane(viewModel: viewModel)
        case .attributes:
            PrincipalAttributesForm(viewModel: viewModel, principal: principal)
        }
    }
}

// The principal count and the owned-object check in the tool's pane bar; Refresh is the scaffold's.
struct UsersRolesPaneControls: View {
    @ObservedObject var viewModel: UsersRolesViewModel

    var body: some View {
        if viewModel.isResolvingDrop {
            StatusLine(String(localized: "Checking owned objects"))
        } else if viewModel.lastLoadedAt != nil {
            Text(viewModel.principalCountText)
                .foregroundStyle(.secondary)
                .monospacedDigit()
        }
    }
}
