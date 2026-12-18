package notify

import "strconv"

// cents formats an amount: no network, so the prefilter skips this file.
func cents(amount int64) string {
	return strconv.FormatInt(amount/100, 10) + "." + strconv.FormatInt(amount%100, 10)
}
