//
//  ResultStatusInputs.swift
//  TablePro
//

import Foundation

struct PaginationCallbacks {
    let onPrevious: () -> Void
    let onNext: () -> Void
    let onPageSizeChange: (Int) -> Void
    let onShowAll: () -> Void
    let onGoToPage: (Int) -> Void
}

struct ResultReadoutCallbacks {
    let onCountExactly: () -> Void
    let onFetchAll: () -> Void

    func perform(_ action: ResultReadoutAction) {
        switch action {
        case .countExactly: onCountExactly()
        case .fetchAll: onFetchAll()
        }
    }
}
