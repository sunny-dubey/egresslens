package notify

import (
	"context"
	"fmt"
	"net/http"
)

type Settings struct{ Endpoint string }

type WebhookClient struct{ http *http.Client }

// the address is built from configuration in a variable, then carried by the request
func (w *WebhookClient) List(ctx context.Context, config Settings) error {
	apiURL := fmt.Sprintf("%s/api/v1/webhooks", config.Endpoint)
	req, _ := http.NewRequestWithContext(ctx, http.MethodGet, apiURL, nil)
	_, err := w.http.Do(req)
	return err
}

// a target only known when the code runs: grouped under the type it's in
func (w *WebhookClient) Deliver(ctx context.Context, target string) error {
	req, _ := http.NewRequestWithContext(ctx, http.MethodPost, target, nil)
	_, err := w.http.Do(req)
	return err
}
