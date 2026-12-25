package dev.bypasstunnel.app

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.view.MotionEvent
import android.view.View
import kotlin.math.min
import kotlin.random.Random

private const val N = 1
private const val E = 2
private const val S = 4
private const val W = 8

private fun rotate(mask: Int): Int = ((mask shl 1) or (mask shr 3)) and 15

/** Поле с трубами: пакет идёт слева от левой верхней клетки и выходит справа из правой нижней. */
class TunnelPuzzleView(context: Context) : View(context) {
    var onSolved: (() -> Unit)? = null
    var size = 4
        private set
    private var tiles = IntArray(0)
    private var lit = BooleanArray(0)
    private var solved = false
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)

    /** Один и тот же уровень всегда даёт одно и то же поле. */
    fun load(level: Int) {
        size = if (level <= 3) 4 else if (level <= 10) 5 else 6
        val rnd = Random(level * 7919L)
        val path = buildPath(rnd)
        tiles = IntArray(size * size) { if (rnd.nextBoolean()) N or S else N or E }
        // Блоки стоят только вне пути решения.
        (0 until size * size).filter { it !in path }.shuffled(rnd).take(size - 2).forEach { tiles[it] = 0 }
        path.forEachIndexed { i, cell ->
            val from = if (i == 0) W else side(cell, path[i - 1])
            val to = if (i == path.lastIndex) E else side(cell, path[i + 1])
            tiles[cell] = from or to
        }
        do {
            for (i in tiles.indices) repeat(rnd.nextInt(4)) { tiles[i] = rotate(tiles[i]) }
        } while (trace())
        solved = false
        invalidate()
    }

    private fun neighbour(cell: Int, dir: Int): Int? {
        val x = cell % size
        val y = cell / size
        return when (dir) {
            N -> if (y > 0) cell - size else null
            S -> if (y < size - 1) cell + size else null
            W -> if (x > 0) cell - 1 else null
            else -> if (x < size - 1) cell + 1 else null
        }
    }

    private fun side(from: Int, to: Int): Int = listOf(N, E, S, W).first { neighbour(from, it) == to }

    private fun buildPath(rnd: Random): List<Int> {
        val path = mutableListOf<Int>()
        val seen = HashSet<Int>()
        fun walk(cell: Int): Boolean {
            seen += cell
            path += cell
            if (cell == size * size - 1) return true
            for (dir in listOf(N, E, S, W).shuffled(rnd)) {
                val next = neighbour(cell, dir) ?: continue
                if (next !in seen && walk(next)) return true
            }
            path.removeAt(path.lastIndex)
            return false
        }
        walk(0)
        return path
    }

    /** Подсвечивает соединённые клетки; true, если пакет дошёл до сервера. */
    private fun trace(): Boolean {
        lit = BooleanArray(size * size)
        if (tiles[0] and W == 0) return false
        val queue = ArrayDeque<Int>()
        lit[0] = true
        queue.add(0)
        while (queue.isNotEmpty()) {
            val cell = queue.removeFirst()
            for (dir in listOf(N, E, S, W)) {
                if (tiles[cell] and dir == 0) continue
                val next = neighbour(cell, dir) ?: continue
                val back = rotate(rotate(dir))
                if (!lit[next] && tiles[next] and back != 0) {
                    lit[next] = true
                    queue.add(next)
                }
            }
        }
        return lit.last() && tiles.last() and E != 0
    }

    override fun onMeasure(widthSpec: Int, heightSpec: Int) {
        val side = min(MeasureSpec.getSize(widthSpec), MeasureSpec.getSize(heightSpec))
        setMeasuredDimension(side, side)
    }

    override fun onDraw(canvas: Canvas) {
        if (tiles.isEmpty()) return
        val cell = width / size.toFloat()
        val gap = context.dp(3).toFloat()
        val radius = context.dp(12).toFloat()
        for (i in tiles.indices) {
            val left = (i % size) * cell
            val top = (i / size) * cell
            paint.style = Paint.Style.FILL
            paint.color = context.getColor(if (tiles[i] == 0) R.color.bg_surface else R.color.bg_card)
            canvas.drawRoundRect(left + gap, top + gap, left + cell - gap, top + cell - gap, radius, radius, paint)
            val cx = left + cell / 2
            val cy = top + cell / 2
            paint.style = Paint.Style.STROKE
            paint.strokeCap = Paint.Cap.ROUND
            paint.strokeWidth = cell * 0.16f
            if (tiles[i] == 0) {
                val r = cell * 0.18f
                paint.color = context.getColor(R.color.status_error)
                paint.strokeWidth = cell * 0.08f
                canvas.drawLine(cx - r, cy - r, cx + r, cy + r, paint)
                canvas.drawLine(cx + r, cy - r, cx - r, cy + r, paint)
                continue
            }
            paint.color = context.getColor(if (lit[i]) R.color.mono_light else R.color.mono_light_muted)
            if (tiles[i] and N != 0) canvas.drawLine(cx, cy, cx, top + gap, paint)
            if (tiles[i] and S != 0) canvas.drawLine(cx, cy, cx, top + cell - gap, paint)
            if (tiles[i] and W != 0) canvas.drawLine(cx, cy, left + gap, cy, paint)
            if (tiles[i] and E != 0) canvas.drawLine(cx, cy, left + cell - gap, cy, paint)
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (event.action == MotionEvent.ACTION_DOWN) return true
        if (event.action != MotionEvent.ACTION_UP || solved) return true
        val cell = width / size.toFloat()
        val x = (event.x / cell).toInt()
        val y = (event.y / cell).toInt()
        if (x !in 0 until size || y !in 0 until size || tiles[y * size + x] == 0) return true
        tiles[y * size + x] = rotate(tiles[y * size + x])
        performClick()
        solved = trace()
        invalidate()
        if (solved) onSolved?.invoke()
        return true
    }
}
