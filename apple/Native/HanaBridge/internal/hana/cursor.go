package hana

import (
	"context"
	"database/sql"
	"sync/atomic"

	hdb "github.com/SAP/go-hdb/driver"
)

const (
	defaultCursorBatchRows = 1_000
	maxCursorBatchRows     = 100_000
	cursorBatchBytes       = 4 << 20
	noCursorMessage        = "no cursor is open for this operation"
)

type cursorRequest struct {
	executeRequest
	BatchRows int `json:"batchRows"`
}

func (r cursorRequest) batchRows() int {
	if r.BatchRows <= 0 {
		return defaultCursorBatchRows
	}
	return min(r.BatchRows, maxCursorBatchRows)
}

type cursor struct {
	op       *operation
	handles  readHandles
	reader   *resultReader
	maxRows  int
	maxBytes int
}

func (c *cursor) close(err error) error {
	return c.handles.close(err, c.op.stopped())
}

// What a cursor's rows are read through. A prepared statement cannot close while its rows are open, and the
// transaction a large object is bound in ends with them, as runInTransaction ends it.
type readHandles struct {
	rows        *sql.Rows
	statement   *sql.Stmt
	transaction *sql.Tx
}

func (h readHandles) close(err error, stopped bool) error {
	err = joinCleanupFailure(err, h.rows.Close())
	if h.statement != nil {
		err = joinCleanupFailure(err, h.statement.Close())
	}
	if h.transaction == nil {
		return err
	}
	if err != nil || stopped {
		if rollbackErr := h.transaction.Rollback(); rollbackErr != nil {
			return unsettledTransaction(err, rollbackErr)
		}
		return err
	}
	if commitErr := h.transaction.Commit(); commitErr != nil {
		return unsettledTransaction(nil, commitErr)
	}
	return nil
}

func (c *cursor) nextBatch() (*rowBatch, error) {
	batch := &rowBatch{maxRows: c.maxRows, maxBytes: c.maxBytes}
	ended, err := c.reader.read(batch)
	batch.done = ended
	return batch, err
}

type openedStatement struct {
	header  *resultEnvelope
	handles readHandles
	columns []columnInfo
}

func (s *session) openCursor(operationID uint64, request cursorRequest) ([]byte, *bridgeError) {
	// Once the result exists a stop sends no CANCEL SESSION: it would mostly reach an idle session, and a refused
	// cancel severs the session. The row loop polls the stop flag, and the forced sever covers an unanswered fetch.
	var resultReady atomic.Bool
	op, conn, failure := s.beginOperation(operationID, func(reason stopReason) {
		if !resultReady.Load() {
			s.interruptStatement(reason)
		}
	})
	if failure != nil {
		return nil, failure
	}
	op.stopAfter(secondsDuration(request.TimeoutSeconds))
	opened, err := openStatement(conn, op, request.executeRequest)
	if err != nil {
		return nil, s.endOperation(op, err)
	}
	if opened.handles.rows == nil {
		s.slot.finish(op)
		opened.header.sessionLost = s.currentState() == sessionLost
		return appendCursorOpenedJSON(nil, opened.header, &rowBatch{done: true}), nil
	}
	resultReady.Store(true)
	// The query timeout covers producing the result. Moving its rows can take far longer.
	op.disarmDeadline()
	current := &cursor{
		op:       op,
		handles:  opened.handles,
		reader:   &resultReader{rows: opened.handles.rows, columns: opened.columns, op: op},
		maxRows:  request.batchRows(),
		maxBytes: cursorBatchBytes,
	}
	batch, failure := s.advance(current)
	if failure != nil {
		return nil, failure
	}
	opened.header.sessionLost = s.currentState() == sessionLost
	return appendCursorOpenedJSON(nil, opened.header, batch), nil
}

func (s *session) fetch(operationID uint64) ([]byte, *bridgeError) {
	current, failure := s.takeCursor(operationID)
	if failure != nil {
		return nil, failure
	}
	batch, failure := s.advance(current)
	if failure != nil {
		return nil, failure
	}
	return appendCursorBatchJSON(nil, batch, s.currentState() == sessionLost), nil
}

func (s *session) closeCursor(operationID uint64) ([]byte, *bridgeError) {
	current, failure := s.takeCursor(operationID)
	if failure != nil {
		return nil, failure
	}
	_, err := runUnderWatchdog(cancelDeadline, s.loseConnection, func() error { return current.close(nil) })
	if isConnectionFailure(err) {
		s.loseConnection()
	}
	s.slot.finish(current.op)
	return appendCursorClosedJSON(nil, s.currentState() == sessionLost), nil
}

func (s *session) advance(current *cursor) (*rowBatch, *bridgeError) {
	batch, err := current.nextBatch()
	if err == nil && !batch.done {
		if s.park(current) {
			return batch, nil
		}
		err = errSlotClosed
	}
	err = current.close(err)
	if failure := s.endOperation(current.op, err); failure != nil {
		return nil, failure
	}
	return batch, nil
}

func (s *session) endOperation(op *operation, err error) *bridgeError {
	op.settle()
	var failure *bridgeError
	if err != nil {
		failure = s.failure(op, err)
	}
	s.slot.finish(op)
	return failure
}

func (s *session) takeCursor(operationID uint64) (*cursor, *bridgeError) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.state == sessionClosed {
		return nil, closedError()
	}
	current := s.parkedCursor
	if current == nil || current.op.id != operationID {
		return nil, internalError(noCursorMessage)
	}
	s.parkedCursor = nil
	return current, nil
}

func (s *session) park(current *cursor) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.state == sessionClosed {
		return false
	}
	s.parkedCursor = current
	return true
}

func openStatement(conn *sql.Conn, op *operation, request executeRequest) (openedStatement, error) {
	if op.stopped() {
		return openedStatement{}, errOperationStopped
	}
	if request.hasParameters() {
		return openPrepared(conn, op, request)
	}
	if routesToExec(request.SQL) {
		envelope, err := runCountingStatement(conn, request.SQL)
		return openedStatement{header: envelope}, err
	}
	rows, err := conn.QueryContext(context.Background(), request.SQL)
	if err != nil {
		return openedStatement{}, err
	}
	return openRows(readHandles{rows: rows})
}

// Binds as runParameterized does, keeping the statement open with its rows.
func openPrepared(conn *sql.Conn, op *operation, request executeRequest) (openedStatement, error) {
	var metadata hdb.StmtMetadata
	statement, err := conn.PrepareContext(hdb.WithStmtMetadata(context.Background(), &metadata), request.SQL)
	if err != nil {
		return openedStatement{}, err
	}
	plan, failure := planPreparedStatement(metadata, *request.Parameters)
	if failure != nil {
		return openedStatement{}, joinCleanupFailure(failure, statement.Close())
	}
	if plan.bindsLob {
		if err := joinCleanupFailure(nil, statement.Close()); err != nil {
			return openedStatement{}, err
		}
		return openInTransaction(conn, op, request, plan)
	}
	if !plan.returnsRows {
		envelope, err := runPrepared(statement, op, request.rowLimit(), plan)
		return openedStatement{header: envelope}, joinCleanupFailure(err, statement.Close())
	}
	// A stop can arrive while the statement is prepared and its values converted.
	if op.stopped() {
		return openedStatement{}, joinCleanupFailure(errOperationStopped, statement.Close())
	}
	rows, err := statement.QueryContext(context.Background(), plan.arguments...)
	if err != nil {
		return openedStatement{}, joinCleanupFailure(err, statement.Close())
	}
	return openRows(readHandles{rows: rows, statement: statement})
}

func openInTransaction(conn *sql.Conn, op *operation, request executeRequest, plan preparedPlan) (openedStatement, error) {
	if !plan.returnsRows {
		envelope, err := runInTransaction(conn, op, request, plan)
		return openedStatement{header: envelope}, err
	}
	transaction, err := conn.BeginTx(context.Background(), nil)
	if err != nil {
		return openedStatement{}, err
	}
	statement, err := transaction.PrepareContext(context.Background(), request.SQL)
	if err == nil {
		var rows *sql.Rows
		if op.stopped() {
			err = errOperationStopped
		} else if rows, err = statement.QueryContext(context.Background(), plan.arguments...); err == nil {
			return openRows(readHandles{rows: rows, statement: statement, transaction: transaction})
		}
		err = joinCleanupFailure(err, statement.Close())
	}
	if rollbackErr := transaction.Rollback(); rollbackErr != nil {
		return openedStatement{}, unsettledTransaction(err, rollbackErr)
	}
	return openedStatement{}, err
}

func openRows(handles readHandles) (openedStatement, error) {
	found, err := moveToFirstResultSet(handles.rows)
	var columns []columnInfo
	if err == nil && found {
		columns, err = describeColumns(handles.rows)
	}
	if err != nil || !found {
		if err = handles.close(err, false); err != nil {
			return openedStatement{}, err
		}
		return openedStatement{header: affectedRowsEnvelope(0)}, nil
	}
	return openedStatement{header: tabularEnvelope(columns), handles: handles, columns: columns}, nil
}
