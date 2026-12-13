// Package litesql is an embedded SQL database in a local file: no network.
package litesql

import (
	"database/sql"
	"database/sql/driver"
	"os"
)

type Driver struct{}

func (d *Driver) Open(name string) (driver.Conn, error) {
	_, err := os.Open(name)
	return nil, err
}

func init() {
	sql.Register("sqlite3", &Driver{})
}
