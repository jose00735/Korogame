// Korogame's addition to Kororythm's library: songs from YouTube, which are not files.
package library

import (
	"encoding/json"
	"os"
	"sync"
	"time"
)

// Streams are the videos that were played, newest first.
type Streams struct {
	mu   sync.Mutex
	file string
	list []*Track
	near map[string]*Track // found, not played yet
}

var web = &Streams{near: map[string]*Track{}}

// OpenStreams reads what was played before.
func OpenStreams(file string) {
	web.mu.Lock()
	defer web.mu.Unlock()
	web.file = file
	if b, err := os.ReadFile(file); err == nil {
		_ = json.Unmarshal(b, &web.list)
	}
}

func fromWeb(id string) (*Track, bool) {
	web.mu.Lock()
	defer web.mu.Unlock()
	if t, ok := web.near[id]; ok {
		return t, true
	}
	for _, t := range web.list {
		if t.ID == id {
			return t, true
		}
	}
	return nil, false
}

// Found remembers search results until Korogame closes.
func Found(ts []*Track) {
	web.mu.Lock()
	defer web.mu.Unlock()
	for _, t := range ts {
		web.near[t.ID] = t
	}
}

// PlayedStream keeps a video in the list of those played. Others are ignored.
func PlayedStream(id string) {
	t, ok := fromWeb(id)
	if !ok {
		return
	}
	web.mu.Lock()
	defer web.mu.Unlock()
	c := *t
	c.LastPlayed = time.Now().Unix()
	list := []*Track{&c}
	for _, o := range web.list {
		if o.ID != id && len(list) < 100 {
			list = append(list, o)
		}
	}
	web.list = list
	if b, err := json.Marshal(list); err == nil && os.WriteFile(web.file+".tmp", b, 0o644) == nil {
		_ = os.Rename(web.file+".tmp", web.file)
	}
}

// Recent lists the videos played, newest first.
func Recent() []*Track {
	web.mu.Lock()
	defer web.mu.Unlock()
	return append([]*Track{}, web.list...)
}
