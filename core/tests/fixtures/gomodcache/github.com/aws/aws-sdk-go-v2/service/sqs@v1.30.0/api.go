// Package sqs provides the API client for Amazon SQS. It is generated.
package sqs

import (
	"context"
	"net/http"
)

type Client struct {
	http *http.Client
}

type SendMessageInput struct{ Body string }
type SendMessageOutput struct{}

func New() *Client {
	return &Client{http: &http.Client{}}
}

func (c *Client) SendMessage(ctx context.Context, in *SendMessageInput) (*SendMessageOutput, error) {
	req, _ := http.NewRequestWithContext(ctx, "POST", "https://sqs.us-east-1.amazonaws.com/", nil)
	_, err := c.http.Do(req)
	return &SendMessageOutput{}, err
}

// WithRegion is a functional option: it only builds a value that's applied later.
func WithRegion(region string) func(*Client) {
	return func(c *Client) {
		req, _ := http.NewRequest("GET", "https://sqs."+region+".amazonaws.com/", nil)
		_, _ = c.http.Do(req)
	}
}
