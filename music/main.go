// korogame-music: Kororythm's player without windows. Korogame writes one JSON request per line and reads one answer
// per line: {"id":1,"do":"state"} -> {"id":1,"ok":{...}} or {"id":1,"error":"..."}. It ends with its input.
package main

import (
	"bufio"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math/rand/v2"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/jose00735/kororythm/desktop/internal/audio"
	"github.com/jose00735/kororythm/desktop/internal/library"
	"github.com/jose00735/kororythm/desktop/internal/player"
	"github.com/jose00735/kororythm/desktop/internal/settings"
)

type request struct {
	ID     int64    `json:"id"`
	Do     string   `json:"do"`
	Text   string   `json:"text"`   // a name, a song, a search or a folder
	Number float64  `json:"number"` // a step or a place
	Artist string   `json:"artist"`
	Album  string   `json:"album"`
	Genre  string   `json:"genre"`
	Query  string   `json:"query"`
	List   []string `json:"list"`
}

type music struct {
	lib     *library.Library
	eng     *audio.Engine
	p       *player.Player
	mu      sync.Mutex
	loading string // the title being opened
	starts  int
	art     map[string]string
	stop    chan struct{} // of the folder watcher
}

func song(t *library.Track) map[string]any {
	return map[string]any{"id": t.ID, "title": t.Title, "artist": t.Artist, "album": t.Album, "ms": t.DurationMs, "web": strings.HasPrefix(t.Path, "https://"), "art": t.HasArt || strings.HasPrefix(t.Path, "https://")}
}
func songs(ts []*library.Track) []any {
	out := make([]any, 0, len(ts))
	for _, t := range ts {
		out = append(out, song(t))
	}
	return out
}

// begin opens a song without keeping Korogame waiting: videos take a few seconds.
func (m *music) begin(title string, f func()) {
	m.mu.Lock()
	m.starts++
	n := m.starts
	m.loading = title
	m.mu.Unlock()
	go func() {
		f()
		m.mu.Lock()
		if m.starts == n {
			m.loading = ""
		}
		m.mu.Unlock()
	}()
}

func (m *music) state() map[string]any {
	s := m.p.State()
	m.mu.Lock()
	loading := m.loading
	m.mu.Unlock()
	out := map[string]any{"playing": s.Playing, "at": s.PositionMs, "ms": s.DurationMs, "volume": s.Volume, "shuffle": s.Shuffle, "repeat": s.Repeat,
		"place": s.Cur, "count": len(s.Queue), "songs": s.Songs, "scanning": s.Scanning, "message": s.Message, "loading": loading}
	if s.Track != nil {
		out["song"] = song(s.Track)
	}
	return out
}

func command(ctx context.Context, args ...string) *exec.Cmd {
	c := exec.CommandContext(ctx, "yt-dlp", args...)
	c.SysProcAttr = &syscall.SysProcAttr{Pdeathsig: syscall.SIGKILL}
	return c
}

var video = regexp.MustCompile(`^[A-Za-z0-9_-]{11}$`)

// youtube searches, or reads a link to a video or a playlist.
func youtube(what string) ([]*library.Track, error) {
	what = strings.TrimSpace(what)
	if what == "" {
		return nil, errors.New("write a name or paste a link first")
	}
	ctx, stop := context.WithTimeout(context.Background(), 45*time.Second)
	defer stop()
	link := regexp.MustCompile(`^(https?://)?([a-z]+\.)?(youtube\.com|youtu\.be)/`).MatchString(what)
	args := []string{"--ignore-config", "-J", "--flat-playlist", "--playlist-end", "200", "--no-warnings"}
	if !link {
		what = "ytsearch25:" + what
	} else {
		if !strings.HasPrefix(what, "http") {
			what = "https://" + what
		}
		if !regexp.MustCompile(`/playlist\?`).MatchString(what) {
			args = append(args, "--no-playlist")
		}
	}
	c := command(ctx, append(args, "--", what)...)
	var why strings.Builder
	c.Stderr = &why
	b, err := c.Output()
	if errors.Is(err, exec.ErrNotFound) {
		return nil, errors.New("yt-dlp is missing: install it with pacman")
	} else if err != nil {
		lines := strings.Split(strings.TrimSpace(why.String()), "\n")
		return nil, errors.New("YouTube: " + strings.TrimPrefix(lines[len(lines)-1], "ERROR: "))
	}
	type entry struct {
		ID       string  `json:"id"`
		Title    string  `json:"title"`
		Channel  string  `json:"channel"`
		Uploader string  `json:"uploader"`
		Duration float64 `json:"duration"`
	}
	var o struct {
		entry
		Entries []entry `json:"entries"`
	}
	if err := json.Unmarshal(b, &o); err != nil {
		return nil, errors.New("YouTube answered something unexpected")
	}
	if o.Entries == nil {
		o.Entries = []entry{o.entry}
	}
	var out []*library.Track
	for _, e := range o.Entries {
		if !video.MatchString(e.ID) || e.Title == "" || strings.HasPrefix(e.Title, "[Private") || strings.HasPrefix(e.Title, "[Deleted") {
			continue // channels and what cannot be played
		}
		who := e.Channel
		if who == "" {
			who = e.Uploader
		}
		out = append(out, &library.Track{ID: "yt-" + e.ID, Path: "https://www.youtube.com/watch?v=" + e.ID, Title: e.Title, Artist: strings.TrimSuffix(who, " - Topic"), Album: "YouTube", Codec: "YouTube", DurationMs: int64(e.Duration * 1000)})
	}
	library.Found(out)
	return out, nil
}

// picture is a cover as text for a web page.
func (m *music) picture(id string) (string, error) {
	m.mu.Lock()
	known, ok := m.art[id]
	m.mu.Unlock()
	if ok {
		return known, nil
	}
	var b []byte
	kind := "image/jpeg"
	if v, web := strings.CutPrefix(id, "yt-"); web && video.MatchString(v) {
		c := http.Client{Timeout: 10 * time.Second}
		r, err := c.Get("https://i.ytimg.com/vi/" + v + "/hqdefault.jpg")
		if err != nil {
			return "", err
		}
		defer r.Body.Close()
		if b, err = io.ReadAll(io.LimitReader(r.Body, 4<<20)); err != nil || r.StatusCode != 200 {
			return "", errors.New("no picture")
		}
	} else if b, kind, ok = m.lib.Art(id); !ok {
		return "", errors.New("no picture")
	}
	out := "data:" + kind + ";base64," + base64.StdEncoding.EncodeToString(b)
	m.mu.Lock()
	if len(m.art) > 30 {
		m.art = map[string]string{}
	}
	m.art[id] = out
	m.mu.Unlock()
	return out, nil
}

func (m *music) watch() {
	if m.stop != nil {
		close(m.stop)
	}
	m.stop = make(chan struct{})
	_ = m.lib.Watch(m.stop)
	go m.lib.Scan()
}

func (m *music) answer(r request) (any, error) {
	f := library.Filter{Artist: r.Artist, Album: r.Album, Genre: r.Genre, Query: r.Query}
	done := func() (any, error) { return m.state(), nil }
	switch r.Do {
	case "state":
	case "levels":
		if !m.eng.Status().Playing {
			return nil, nil
		}
		return base64.StdEncoding.EncodeToString(m.eng.Levels()), nil
	case "toggle":
		title := ""
		if s := m.p.State(); s.Track != nil && m.eng.Status().ID == "" {
			title = s.Track.Title // the first time after a start it has to be opened
		}
		if title == "" {
			m.p.Toggle()
			break
		}
		m.begin(title, m.p.Toggle)
	case "pause":
		m.p.Pause()
	case "next":
		m.begin("", m.p.Next)
	case "prev":
		m.begin("", m.p.Prev)
	case "seek":
		m.p.SeekMs(max(0, m.eng.Status().PositionMs+int64(r.Number*1000)))
	case "volume":
		m.p.SetVolume(max(0, min(1, r.Number)))
	case "shuffle":
		m.p.SetShuffle(r.Text == "1")
	case "repeat":
		for range 3 {
			if m.p.State().Repeat != r.Text {
				m.p.CycleRepeat()
			}
		}
	case "songs":
		return songs(m.lib.Songs(f)), nil
	case "artists":
		return m.lib.Artists(), nil
	case "albums":
		return m.lib.Albums(r.Artist), nil
	case "genres":
		return m.lib.Genres(), nil
	case "recent":
		return songs(library.Recent()), nil
	case "youtube":
		ts, err := youtube(r.Text)
		return songs(ts), err
	case "queue":
		out := []any{}
		for _, i := range m.p.State().Queue {
			if t, ok := m.lib.Get(i.ID); ok {
				out = append(out, song(t))
			} else {
				out = append(out, map[string]any{"title": "?"})
			}
		}
		return out, nil
	case "jump":
		m.begin("", func() { m.p.PlayAt(int(r.Number)) })
	case "clear":
		m.p.Clear()
	case "add":
		if t, ok := m.lib.Get(r.Text); ok {
			m.begin("", func() { m.p.Enqueue([]string{t.ID}, false) })
		}
	case "play": // these songs, or those that match, from one of them on
		ids := r.List
		if ids == nil {
			for _, t := range m.lib.Songs(f) {
				ids = append(ids, t.ID)
			}
		}
		if len(ids) == 0 {
			return nil, errors.New("there are no songs here")
		}
		at := 0
		for i, id := range ids {
			if id == r.Text {
				at = i
			}
		}
		if r.Text == "" && m.p.State().Shuffle {
			at = rand.IntN(len(ids))
		}
		title := ""
		if t, ok := m.lib.Get(ids[at]); ok {
			title = t.Title
		}
		m.begin(title, func() { m.p.PlayTracks(ids, at, "") })
	case "art":
		return m.picture(r.Text)
	case "folders":
		if r.List != nil {
			m.lib.SetFolders(r.List)
			m.watch()
		}
		return m.lib.Folders(), nil
	case "scan":
		go m.lib.Scan()
	default:
		return nil, fmt.Errorf("unknown request %q", r.Do)
	}
	return done()
}

func main() {
	if len(os.Args) == 2 && os.Args[1] == "--version" {
		fmt.Println("korogame-music, with Kororythm's engine")
		return
	}
	if len(os.Args) != 2 {
		fmt.Fprintln(os.Stderr, "korogame-music <folder for its library>")
		os.Exit(2)
	}
	dir := os.Args[1]
	if err := os.MkdirAll(dir, 0o755); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	library.OpenStreams(filepath.Join(dir, "youtube.json"))
	set := settings.Open(filepath.Join(dir, "settings.json"))
	m := &music{lib: library.Open(filepath.Join(dir, "library.json")), eng: audio.NewEngine(), art: map[string]string{}}
	m.p = player.New(m.lib, m.eng, set)
	last := ""
	m.p.OnChange(func() {
		if st := m.eng.Status(); st.Playing && st.ID != last {
			last = st.ID
			library.PlayedStream(st.ID)
		}
	})
	if _, err := audio.OpenOutput(m.eng); err != nil {
		fmt.Fprintln(os.Stderr, "no sound:", err)
	}
	m.watch()
	var out sync.Mutex
	in := bufio.NewScanner(os.Stdin)
	in.Buffer(nil, 16<<20)
	for in.Scan() {
		var r request
		if err := json.Unmarshal(in.Bytes(), &r); err != nil {
			fmt.Fprintln(os.Stderr, "request:", err)
			continue
		}
		go func() {
			v, err := m.answer(r)
			a := map[string]any{"id": r.ID, "ok": v}
			if err != nil {
				a = map[string]any{"id": r.ID, "error": err.Error()}
			}
			b, _ := json.Marshal(a)
			out.Lock()
			os.Stdout.Write(append(b, '\n'))
			out.Unlock()
		}()
	}
	m.eng.Stop()
	_ = m.lib.Save()
	_ = set.Save()
}
