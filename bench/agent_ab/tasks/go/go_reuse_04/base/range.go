package daterange

import (
	"errors"
	"time"
)

// ClampWindow clamps an inclusive date window to available bounds.
func ClampWindow(start string, end string, earliest string, latest string) (string, string, error) {
	startDay, err := time.Parse("2006-01-02", start)
	if err != nil {
		return "", "", errors.New("invalid start date")
	}
	endDay, err := time.Parse("2006-01-02", end)
	if err != nil {
		return "", "", errors.New("invalid end date")
	}
	floor, err := time.Parse("2006-01-02", earliest)
	if err != nil {
		return "", "", errors.New("invalid earliest date")
	}
	ceiling, err := time.Parse("2006-01-02", latest)
	if err != nil {
		return "", "", errors.New("invalid latest date")
	}
	if startDay.After(endDay) {
		return "", "", errors.New("start must not be after end")
	}
	if endDay.Before(floor) || startDay.After(ceiling) {
		return "", "", errors.New("range is outside window")
	}
	if startDay.Before(floor) {
		startDay = floor
	}
	if endDay.After(ceiling) {
		endDay = ceiling
	}
	return startDay.Format("2006-01-02"), endDay.Format("2006-01-02"), nil
}
