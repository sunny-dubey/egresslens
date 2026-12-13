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
