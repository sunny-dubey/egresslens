// Package sqlb builds SQL statements and runs them on a *sql.DB.
package sqlb

import (
	"context"
	"database/sql"
)

type Select struct {
	db    *sql.DB
	table string
}

func From(db *sql.DB, table string) *Select { return &Select{db: db, table: table} }

func (s *Select) Count(ctx context.Context) (int, error) {
	var n int
	err := s.db.QueryRowContext(ctx, "select count(*) from "+s.table).Scan(&n)
	return n, err
}
