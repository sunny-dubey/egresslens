// Package pq is a pure Go Postgres driver for the database/sql package.
package pq

import (
	"database/sql"
	"database/sql/driver"
	"net"
)

type Driver struct{}

func (d *Driver) Open(name string) (driver.Conn, error) { return dial(name) }

func dial(name string) (driver.Conn, error) {
	_, err := net.Dial("tcp", name)
	return nil, err
}

func init() {
	sql.Register("postgres", &Driver{})
}
