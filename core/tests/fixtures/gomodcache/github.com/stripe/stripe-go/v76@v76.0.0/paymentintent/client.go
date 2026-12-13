package paymentintent

import "net/http"

func New(params interface{}) (interface{}, error) {
	_, err := http.Post("https://api.stripe.com/v1/payment_intents", "application/x-www-form-urlencoded", nil)
	return nil, err
}
