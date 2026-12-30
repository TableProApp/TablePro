//
//  ExportSheetPresenter.swift
//  TablePro
//

import AppKit
import SwiftUI

@MainActor
internal final class ExportSheetPresenter {
    private var sheetWindow: NSWindow?
    private weak var parentWindow: NSWindow?
    internal let sheetWork = SheetWorkScope()

    internal init() {}

    internal var isPresenting: Bool {
        sheetWindow != nil
    }

    @discardableResult
    internal func present(_ request: DataSourceExportRequest, on parent: NSWindow) -> Bool {
        present(.dataSource(request), on: parent)
    }

    @discardableResult
    internal func present(_ mode: ExportMode, on parent: NSWindow) -> Bool {
        guard sheetWindow == nil, parent.attachedSheet == nil else { return false }
        let hosting = NSHostingController(
            rootView: ExportDialog(isPresented: presentationBinding, mode: mode, sheetWork: sheetWork)
        )
        let sheet = NSWindow(contentViewController: hosting)
        sheet.isReleasedWhenClosed = false
        sheetWindow = sheet
        parentWindow = parent
        parent.beginSheet(sheet)
        return true
    }

    // The window closing; the dialog's own close comes through the binding, with nothing running.
    internal func dismiss() {
        sheetWork.stopAll()
        endSheet()
    }

    private func endSheet() {
        guard let sheet = sheetWindow else { return }
        sheetWindow = nil
        let parent = parentWindow
        parentWindow = nil
        if let parent {
            parent.endSheet(sheet)
        } else {
            sheet.orderOut(nil)
        }
        sheet.contentViewController = nil
    }

    private var presentationBinding: Binding<Bool> {
        Binding(
            get: { [weak self] in self?.sheetWindow != nil },
            set: { [weak self] isPresented in
                guard !isPresented else { return }
                self?.endSheet()
            }
        )
    }
}

// One export at a time. Reference-typed so the running-work entry and the sheet stop the same run.
@MainActor
internal final class ExportRun {
    var service: ExportService?
    var task: Task<Void, Never>?
    var job: SheetJob?
    private(set) var isStopRequested = false

    func reset() {
        service = nil
        isStopRequested = false
    }

    // Before a service exists the task is cancelled to end the lease wait. After, only the service
    // stops: a cancelled consumer can end a row stream normally and let a format save a cut file.
    func stop() {
        isStopRequested = true
        guard let service else {
            task?.cancel()
            return
        }
        service.cancelExport()
    }
}
