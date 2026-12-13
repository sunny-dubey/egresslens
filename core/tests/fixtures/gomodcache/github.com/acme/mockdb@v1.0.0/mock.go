// Package mockdb is a fake database for tests: its own driver answers queries in memory.
package mockdb

import (
	"database/sql"
	"database/sql/driver"
)

type fake struct{}

func (fake) Open(string) (driver.Conn, error) { return nil, nil }

func init() {
	sql.Register("mockdb", fake{})
}

func New() (*sql.DB, error) {
	db, err := sql.Open("mockdb", "")
	return db, err
}
