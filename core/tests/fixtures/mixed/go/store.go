package notify

import (
	"context"
	"database/sql"

	"github.com/acme/mockdb"
	"github.com/acme/sqlb"

	_ "github.com/acme/litesql" // a local driver: never what the database calls talk to
	_ "github.com/lib/pq"
)

type Store struct{ db *sql.DB }

func OpenStore(dsn string) (*Store, error) {
	db, err := sql.Open("postgres", dsn)
	if err != nil {
		return nil, err
	}
	return &Store{db: db}, db.Ping()
}

func (s *Store) Count(ctx context.Context) (int, error) {
	var n int
	err := s.db.QueryRowContext(ctx, "select count(*) from users").Scan(&n)
	return n, err
}

// a transaction from a receiver field: tx is followed like s.db
func (s *Store) Save(ctx context.Context) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx, "insert into users default values"); err != nil {
		return err
	}
	return tx.Commit()
}

// a query builder that only reaches the network through database/sql talks to the same database
func (s *Store) Orders(ctx context.Context) (int, error) {
	return sqlb.From(s.db, "orders").Count(ctx)
}

// a mock with its own in-memory driver isn't the database
func Fake() (*sql.DB, error) {
	return mockdb.New()
}
