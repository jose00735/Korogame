// Korogame's additions to Kororythm's engine on Linux: every format ffmpeg knows, and sound straight from YouTube.
package audio

import (
	"bufio"
	"context"
	"crypto/rand"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net"
	"net/http"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"
)

// Others are the formats that ffmpeg reads for us.
var Others = map[string]bool{".m4a": true, ".aac": true, ".ogg": true, ".oga": true, ".opus": true, ".wav": true, ".wma": true, ".aif": true, ".aiff": true, ".ape": true, ".wv": true}

const ahead = OutRate * 2 * 45 // samples kept ready: 45 seconds

// ffmpeg decodes ahead in its own time, so a slow network never stops the player.
type ffmpeg struct {
	in     string
	frames int64
	mu     sync.Mutex
	room   *sync.Cond
	buf    []float32
	done   bool
	err    error
	stop   context.CancelFunc
	run    int // counts starts: an older reader stops writing
}

func command(ctx context.Context, name string, args ...string) *exec.Cmd {
	c := exec.CommandContext(ctx, name, args...)
	c.SysProcAttr = &syscall.SysProcAttr{Pdeathsig: syscall.SIGKILL}
	return c
}

func openOther(path string) (Decoder, error) {
	d := &ffmpeg{in: path}
	d.room = sync.NewCond(&d.mu)
	if strings.HasPrefix(path, "https://") {
		s, err := resolve(path)
		if err != nil {
			return nil, err
		}
		d.in, d.frames = s.local, int64(s.seconds*OutRate)
	} else {
		in, err := probeOther(path)
		if err != nil {
			return nil, err
		}
		d.frames = in.DurationMs * OutRate / 1000
	}
	d.start(0)
	// Until there is something to play, or it is clear that there never will be.
	end := time.Now().Add(20 * time.Second)
	for {
		d.mu.Lock()
		n, done, err := len(d.buf), d.done, d.err
		d.mu.Unlock()
		if n >= OutRate || done && n > 0 {
			return d, nil
		}
		if done || time.Now().After(end) {
			d.Close()
			if err == nil {
				err = errors.New("there is no sound in it, or the connection is too slow")
			}
			return nil, err
		}
		time.Sleep(20 * time.Millisecond)
	}
}

func (d *ffmpeg) start(at float64) {
	ctx, stop := context.WithCancel(context.Background())
	d.mu.Lock()
	if d.stop != nil {
		d.stop()
	}
	d.stop, d.buf, d.done, d.err = stop, nil, false, nil
	d.run++
	run := d.run
	d.room.Broadcast()
	d.mu.Unlock()
	args := []string{"-nostdin", "-hide_banner", "-loglevel", "error"}
	if at > 0 {
		args = append(args, "-ss", strconv.FormatFloat(at, 'f', 3, 64))
	}
	args = append(args, "-i", d.in, "-vn", "-f", "f32le", "-ac", "2", "-ar", strconv.Itoa(OutRate), "-")
	c := command(ctx, "ffmpeg", args...)
	var why strings.Builder
	c.Stderr = &why
	out, err := c.StdoutPipe()
	if err == nil {
		err = c.Start()
	}
	if err != nil {
		d.end(run, err)
		return
	}
	go func() {
		r, raw := bufio.NewReaderSize(out, 1<<16), make([]byte, 1<<14)
		for {
			n, err := io.ReadFull(r, raw)
			part := make([]float32, n/4)
			for i := range part {
				part[i] = math.Float32frombits(binary.LittleEndian.Uint32(raw[4*i:]))
			}
			d.mu.Lock()
			for d.run == run && len(d.buf) > ahead {
				d.room.Wait()
			}
			mine := d.run == run
			if mine {
				d.buf = append(d.buf, part...)
			}
			d.mu.Unlock()
			if !mine || err != nil {
				break
			}
		}
		stop()
		err := c.Wait()
		if t := strings.TrimSpace(why.String()); err != nil && t != "" {
			lines := strings.Split(t, "\n")
			err = errors.New(lines[len(lines)-1])
		}
		d.end(run, err)
	}()
}

func (d *ffmpeg) end(run int, err error) {
	d.mu.Lock()
	if d.run == run {
		d.done, d.err = true, err
	}
	d.mu.Unlock()
}

func (d *ffmpeg) Read(dst []float32) (int, error) {
	d.mu.Lock()
	defer d.mu.Unlock()
	n := copy(dst, d.buf[:len(d.buf)/2*2])
	d.buf = d.buf[n:]
	d.room.Broadcast()
	if n < len(dst) {
		if d.done {
			return n / 2, io.EOF
		}
		clear(dst[n:]) // the network is slower than the music: silence, not a stop
		return len(dst) / 2, nil
	}
	return n / 2, nil
}
func (d *ffmpeg) SampleRate() int { return OutRate }
func (d *ffmpeg) Channels() int   { return 2 }
func (d *ffmpeg) Frames() int64   { return d.frames }
func (d *ffmpeg) SeekFrame(f int64) error {
	d.start(float64(max(f, 0)) / OutRate)
	return nil
}
func (d *ffmpeg) Close() error {
	d.mu.Lock()
	d.run++
	d.done = true
	if d.stop != nil {
		d.stop()
	}
	d.room.Broadcast()
	d.mu.Unlock()
	return nil
}

func probeOther(path string) (Info, error) {
	ctx, stop := context.WithTimeout(context.Background(), 20*time.Second)
	defer stop()
	out, err := command(ctx, "ffprobe", "-v", "error", "-select_streams", "a:0", "-show_entries", "stream=codec_name,sample_rate,channels:format=duration,bit_rate", "-of", "json", "file:"+path).Output()
	if err != nil {
		return Info{}, errors.New("ffmpeg cannot read this file")
	}
	var o struct {
		Streams []struct {
			Codec    string `json:"codec_name"`
			Rate     string `json:"sample_rate"`
			Channels int    `json:"channels"`
		} `json:"streams"`
		Format struct {
			Duration string `json:"duration"`
			Bits     string `json:"bit_rate"`
		} `json:"format"`
	}
	if json.Unmarshal(out, &o) != nil || len(o.Streams) == 0 {
		return Info{}, errors.New("there is no sound in this file")
	}
	in := Info{Codec: strings.ToUpper(o.Streams[0].Codec), Channels: o.Streams[0].Channels}
	in.SampleRate, _ = strconv.Atoi(o.Streams[0].Rate)
	s, _ := strconv.ParseFloat(o.Format.Duration, 64)
	b, _ := strconv.Atoi(o.Format.Bits)
	in.DurationMs, in.BitrateKb = int64(s*1000), b/1000
	return in, nil
}

// web is the sound of one video. YouTube answers small pieces quickly and refuses or slows down large ones, so
// ffmpeg gets it from this program, which fetches and keeps pieces.
type web struct {
	link    string
	seconds float64
	size    int64
	local   string
	mu      sync.Mutex
	url     string
	head    map[string]string
	pieces  map[int64][]byte
	order   []int64
}

const piece = 1 << 20

var (
	webs   = map[string]*web{}
	websMu sync.Mutex
	server string // the address of this program, only on this computer
	client = http.Client{Timeout: 25 * time.Second}
)

// resolve asks yt-dlp for the sound of a video. It is the sound alone: YouTube's advertising is a separate
// video that is never requested.
func resolve(link string) (*web, error) {
	websMu.Lock()
	w := webs[link]
	websMu.Unlock()
	if w != nil {
		return w, nil
	}
	w = &web{link: link, pieces: map[int64][]byte{}}
	var err error
	for range 3 { // now and then YouTube refuses a link at once
		if err = w.renew(); err != nil {
			return nil, err
		}
		if _, err = w.piece(0); err == nil {
			break
		}
	}
	if err != nil {
		return nil, err
	}
	websMu.Lock()
	defer websMu.Unlock()
	if server == "" {
		l, err := net.Listen("tcp", "127.0.0.1:0")
		if err != nil {
			return nil, err
		}
		secret := rand.Text() // other programs cannot ask
		server = "http://" + l.Addr().String() + "/" + secret + "/"
		go http.Serve(l, http.HandlerFunc(func(out http.ResponseWriter, r *http.Request) {
			websMu.Lock()
			var w *web
			for _, x := range webs {
				if r.URL.Path == "/"+secret+"/"+name(x.link) {
					w = x
				}
			}
			websMu.Unlock()
			if w == nil {
				http.NotFound(out, r)
				return
			}
			out.Header().Set("Content-Type", "application/octet-stream")
			http.ServeContent(out, r, "", time.Time{}, &reader{w: w})
		}))
	}
	w.local = server + name(link)
	if len(webs) > 4 { // the pieces of songs from before
		webs = map[string]*web{}
	}
	webs[link] = w
	return w, nil
}
func name(link string) string { return hex.EncodeToString([]byte(link)) }

// renew gets a new address: they stay valid for some hours only.
func (w *web) renew() error {
	ctx, stop := context.WithTimeout(context.Background(), 60*time.Second)
	defer stop()
	c := command(ctx, "yt-dlp", "--ignore-config", "-J", "--no-playlist", "--no-warnings", "-f", "bestaudio[protocol=https][abr<=170]/bestaudio[protocol=https]/best[protocol=https]", "--", w.link)
	var why strings.Builder
	c.Stderr = &why
	out, err := c.Output()
	if errors.Is(err, exec.ErrNotFound) {
		return errors.New("yt-dlp is missing: install it with pacman")
	} else if err != nil {
		lines := strings.Split(strings.TrimSpace(why.String()), "\n")
		return errors.New("YouTube: " + strings.TrimPrefix(lines[len(lines)-1], "ERROR: "))
	}
	var o struct {
		URL      string            `json:"url"`
		Duration float64           `json:"duration"`
		Headers  map[string]string `json:"http_headers"`
	}
	if err := json.Unmarshal(out, &o); err != nil || !strings.HasPrefix(o.URL, "https://") {
		return errors.New("YouTube gave no sound for this video")
	}
	w.mu.Lock()
	w.url, w.head, w.seconds = o.URL, o.Headers, o.Duration
	w.mu.Unlock()
	return nil
}

func (w *web) piece(n int64) ([]byte, error) {
	w.mu.Lock()
	b, ok := w.pieces[n]
	url, head := w.url, w.head
	w.mu.Unlock()
	if ok {
		return b, nil
	}
	r, err := http.NewRequest("GET", url, nil)
	if err != nil {
		return nil, err
	}
	for k, v := range head {
		if !strings.EqualFold(k, "Accept-Encoding") {
			r.Header.Set(k, v)
		}
	}
	r.Header.Set("Range", fmt.Sprintf("bytes=%d-%d", n*piece, (n+1)*piece-1))
	a, err := client.Do(r)
	if err != nil {
		return nil, err
	}
	defer a.Body.Close()
	if a.StatusCode != http.StatusPartialContent {
		return nil, fmt.Errorf("YouTube refused this video (%s)", a.Status)
	}
	if b, err = io.ReadAll(io.LimitReader(a.Body, piece)); err != nil {
		return nil, err
	}
	w.mu.Lock()
	defer w.mu.Unlock()
	if _, all, ok := strings.Cut(a.Header.Get("Content-Range"), "/"); ok {
		w.size, _ = strconv.ParseInt(all, 10, 64)
	}
	if w.pieces[n] == nil {
		w.pieces[n] = b
		w.order = append(w.order, n)
		if len(w.order) > 40 { // of very long ones only what is near
			delete(w.pieces, w.order[0])
			w.order = w.order[1:]
		}
	}
	return b, nil
}

type reader struct {
	w  *web
	at int64
}

func (r *reader) Read(p []byte) (int, error) {
	if r.at >= r.w.size {
		return 0, io.EOF
	}
	var b []byte
	var err error
	for i := range 6 { // the network may be away for a moment
		if b, err = r.w.piece(r.at / piece); err == nil {
			break
		}
		time.Sleep(time.Duration(i) * time.Second)
		if i%2 == 1 {
			_ = r.w.renew()
		}
	}
	if err != nil {
		return 0, err
	}
	from := int(r.at % piece)
	if from >= len(b) {
		return 0, io.ErrUnexpectedEOF
	}
	n := copy(p, b[from:])
	r.at += int64(n)
	return n, nil
}
func (r *reader) Seek(to int64, from int) (int64, error) {
	switch from {
	case io.SeekCurrent:
		to += r.at
	case io.SeekEnd:
		to += r.w.size
	}
	r.at = to
	return to, nil
}

// OpenOutput plays through pacat, from the same package as the library Korogame uses. It comes back by itself
// when the sound system starts again, and leaves the sound system alone while nothing plays.
func OpenOutput(e *Engine) (Output, error) {
	o := &pacat{}
	go func() {
		samples, raw := make([]float32, OutRate/50*2), make([]byte, OutRate/50*8)
		var c *exec.Cmd
		var to io.WriteCloser
		end := func() {
			if c != nil {
				to.Close()
				_ = c.Process.Kill()
				_ = c.Wait()
				c = nil
			}
		}
		quiet := 0
		for !o.stop.Load() {
			if e.Status().Playing {
				quiet = 0
			} else if quiet++; quiet > 100 {
				end()
				time.Sleep(50 * time.Millisecond)
				continue
			}
			if c == nil {
				c = command(context.Background(), "pacat", "--playback", "--raw", "--format=float32le", "--rate="+strconv.Itoa(OutRate), "--channels=2", "--latency-msec=80", "--client-name=Korogame", "--stream-name=Music")
				r, w, err := os.Pipe()
				if err == nil {
					// A short queue: pause and volume answer at once.
					_, _, _ = syscall.Syscall(syscall.SYS_FCNTL, w.Fd(), syscall.F_SETFL, 0)
					_, _, _ = syscall.Syscall(syscall.SYS_FCNTL, w.Fd(), 1031, 16384) // F_SETPIPE_SZ
					c.Stdin = r
					err = c.Start()
					r.Close()
				}
				if err != nil {
					fmt.Fprintln(os.Stderr, "no sound:", err)
					c = nil
					time.Sleep(2 * time.Second)
					continue
				}
				to = w
			}
			e.Read(samples)
			for i, v := range samples {
				binary.LittleEndian.PutUint32(raw[4*i:], math.Float32bits(v))
			}
			if _, err := to.Write(raw); err != nil {
				end()
				time.Sleep(time.Second)
			}
		}
		end()
	}()
	return o, nil
}

type pacat struct{ stop atomic.Bool }

func (o *pacat) Close() error { o.stop.Store(true); return nil }
