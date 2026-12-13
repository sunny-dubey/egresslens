package notify

import (
	"context"
	"net/http"
	"os"

	"github.com/aws/aws-sdk-go-v2/service/sqs"
	"github.com/stripe/stripe-go/v76/paymentintent"
)

func Send(ctx context.Context, c *sqs.Client) error {
	_, err := c.SendMessage(ctx, nil)
	req, _ := http.NewRequest("POST", "https://api.twilio.com/2010-04-01/Messages.json", nil)
	_, err = http.DefaultClient.Do(req)
	return err
}

func Pay() {
	key := os.Getenv("STRIPE_KEY")
	_ = key
	paymentintent.New(nil)
}

type Notifier struct{ q *sqs.Client }

func (n *Notifier) queue() *sqs.Client { return n.q }

// calls through a method's declared result type; a functional option isn't a call
func (n *Notifier) Flush(ctx context.Context) {
	_ = sqs.WithRegion("eu-west-1")
	_, _ = n.queue().SendMessage(ctx, nil)
}
